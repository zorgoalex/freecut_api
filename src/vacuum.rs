use std::collections::HashSet;

use cut_optimizer_2d::{CutPiece, Optimizer, PatternDirection as CutPatternDirection, StockPiece};

use crate::models::{
    OptimizeRequest, PatternDirection, Placement, Rotation, Solution, Trim, UnplacedItem,
    VacuumAlgorithm, VacuumDirection, VacuumTelemetry, VacuumUsedBbox,
};

const EPS: f64 = 1.0e-7;
// A heterogeneous width-first row uses bounded two-part lookahead. Medium real
// jobs can legitimately need the full probe allowance; a smaller linear budget
// aborts after the first row and silently falls back to the legacy planner.
const MIN_WIDTH_FIRST_PROBES: usize = 2_000_000;
const MAX_WIDTH_FIRST_PROBES: usize = 2_000_000;
const WIDTH_FIRST_PROBES_PER_PART: usize = 2_000;
const MAX_WIDTH_FIRST_SEEDS: usize = 32;
const EXTREME_SEEDS_PER_METRIC: usize = 6;
const MAX_NESTED_WIDTH_FIRST_PARTS: usize = 256;
const VACUUM_SCALE: f64 = 1000.0;
const MAX_LEGACY_FIT_CHECKS: usize = 25_000_000;
const MAX_HOMOGENEOUS_COMBINATIONS: usize = 25_000_000;
// Film is pulled from the start of the long stock side; the bath has marks at
// these distances, so a sheet ending before a mark consumes one metre less.
const VACUUM_FILM_MARKS_MM: [f64; 2] = [800.0, 1800.0];
// Same tolerance as ERP's bath film zones, so both sides count the same marks.
const VACUUM_FILM_MARK_EPS: f64 = 1.0e-6;
const MAX_MIN_FILM_PARTS: usize = 256;
const MIN_FILM_ORDERS: usize = 4_000;
const MIN_FILM_PROBES: usize = 40_000_000;
const MIN_FILM_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

pub(crate) struct VacuumLayoutResult {
    pub solutions: Vec<Solution>,
    pub unplaced_items: Vec<UnplacedItem>,
    pub telemetry: VacuumTelemetry,
}

#[derive(Clone)]
struct VacuumPart {
    seq: usize,
    item_id: String,
    instance: u32,
    width_mm: f64,
    height_mm: f64,
    can_rotate: bool,
    pattern_direction: PatternDirection,
}

#[derive(Clone)]
struct RowPart {
    part: VacuumPart,
    width_mm: f64,
    height_mm: f64,
    rotated: bool,
}

#[derive(Clone)]
struct VacuumRow {
    parts: Vec<RowPart>,
    cross_size_mm: f64,
}

#[derive(Clone)]
struct VacuumCandidate {
    strategy: &'static str,
    rows: Vec<VacuumRow>,
    score: VacuumScore,
}

#[derive(Clone)]
struct VacuumPlan {
    axis: VacuumDirection,
    strategy: &'static str,
    loads: Vec<Vec<VacuumRow>>,
    remaining: Vec<VacuumPart>,
}

struct VacuumPlacementPlan {
    strategy: &'static str,
    loads: Vec<Vec<Placement>>,
    remaining: Vec<VacuumPart>,
}

struct VacuumSearchBudget {
    remaining: usize,
    exhausted: bool,
}

struct VacuumSeedPortfolio {
    orders: [Vec<usize>; 6],
    cursors: [usize; 6],
    stable_order: Vec<usize>,
    stable_cursor: usize,
}

impl VacuumSearchBudget {
    fn for_parts(part_count: usize) -> Self {
        Self {
            remaining: part_count
                .saturating_mul(WIDTH_FIRST_PROBES_PER_PART)
                .clamp(MIN_WIDTH_FIRST_PROBES, MAX_WIDTH_FIRST_PROBES),
            exhausted: false,
        }
    }

    fn legacy() -> Self {
        Self {
            remaining: MAX_LEGACY_FIT_CHECKS,
            exhausted: false,
        }
    }

    fn probe(&mut self) -> bool {
        if self.remaining == 0 {
            self.exhausted = true;
            return false;
        }
        self.remaining -= 1;
        true
    }
}

#[derive(Clone, Copy)]
struct VacuumScore {
    placed_count: usize,
    unplaced_count: usize,
    coverage_ratio: f64,
    bbox_width_ratio: f64,
    bbox_height_ratio: f64,
    bbox_area_ratio: f64,
    edge_offset: f64,
    homogeneous: bool,
}

#[derive(Clone, Copy)]
struct RowType {
    cross_mm: f64,
    width_mm: f64,
    height_mm: f64,
    rotated: bool,
    capacity: usize,
    max_rows: usize,
}

#[derive(Clone, Copy)]
enum VacuumSorter {
    Area,
    LongSide,
    ShortSide,
}

pub(crate) fn run_vacuum_layout(req: &OptimizeRequest) -> Result<VacuumLayoutResult, String> {
    if req.stock.len() != 1 {
        return Err("layout_mode=vacuum_table requires exactly one stock entry".to_string());
    }

    let stock = &req.stock[0];
    let trim = req.params.trim_mm;
    let usable_width = stock.width_mm - trim.left - trim.right;
    let usable_height = stock.height_mm - trim.top - trim.bottom;
    if usable_width <= 0.0 || usable_height <= 0.0 {
        return Err("trim exceeds stock dimensions".to_string());
    }

    let gap_mm = req.params.kerf_mm + req.params.spacing_mm;
    let requested_direction = req
        .params
        .vacuum
        .as_ref()
        .and_then(|vacuum| vacuum.direction)
        .unwrap_or(VacuumDirection::Optimal);

    let (remaining, mut unplaced_items) = collect_vacuum_parts(req, usable_width, usable_height);
    let max_sheets = match stock.qty {
        Some(qty) if qty > 0 => qty,
        _ => remaining.len().max(1) as u32,
    };

    let concrete_axis = match requested_direction {
        VacuumDirection::Optimal => physical_width_axis(stock.width_mm, stock.height_mm),
        direction => direction,
    };
    let baseline = build_legacy_plan(
        &remaining,
        concrete_axis,
        usable_width,
        usable_height,
        gap_mm,
        max_sheets,
    )
    .ok_or_else(|| "vacuum baseline search budget exceeded".to_string())?;
    let row_plan = if requested_direction == VacuumDirection::Optimal {
        build_width_first_plan(
            &remaining,
            concrete_axis,
            usable_width,
            usable_height,
            gap_mm,
            max_sheets,
        )
        .filter(|advanced| {
            plan_is_valid(advanced, &remaining, usable_width, usable_height, gap_mm)
                && width_first_plan_is_better(advanced, &baseline, gap_mm)
        })
        .unwrap_or(baseline)
    } else {
        baseline
    };

    let chosen_direction = row_plan.axis;
    // The 2D nested planner keeps each part's allowed orientation, so it also
    // serves directional (textured) profiles: shelf rows alone leave the tail
    // of the sheet unused whenever a part is wider than every existing row.
    let nested_plan = nested_width_first_enabled(remaining.len())
        .then(|| {
            build_nested_width_first_plan(
                &remaining,
                chosen_direction,
                usable_width,
                usable_height,
                gap_mm,
                max_sheets,
            )
        })
        .flatten();
    let nested_wins = nested_plan
        .as_ref()
        .is_some_and(|nested| nested_plan_is_better(nested, &row_plan, chosen_direction, gap_mm));
    let row_placement_plan = |row_plan: VacuumPlan| VacuumPlacementPlan {
        strategy: row_plan.strategy,
        loads: row_plan
            .loads
            .iter()
            .map(|rows| {
                rows_to_placements(rows, chosen_direction, usable_width, usable_height, gap_mm)
            })
            .collect(),
        remaining: row_plan.remaining,
    };

    let algorithm = req
        .params
        .vacuum
        .as_ref()
        .and_then(|vacuum| vacuum.algorithm)
        .unwrap_or_default();
    let as_sheets = |loads: Vec<Vec<Placement>>| {
        loads
            .into_iter()
            .enumerate()
            .map(|(sheet_index, placements)| Solution {
                stock_id: stock.id.clone(),
                index: sheet_index as u32,
                width_mm: stock.width_mm,
                height_mm: stock.height_mm,
                trim_mm: trim,
                placements,
            })
            .collect::<Vec<_>>()
    };

    let leftovers = |load_count: usize, parts: Vec<VacuumPart>| {
        let at_limit = matches!(stock.qty, Some(qty) if qty > 0 && load_count >= qty as usize);
        let reason = if at_limit { "qty_limit" } else { "no_space" };
        parts.into_iter().map(move |part| UnplacedItem {
            item_id: part.item_id,
            instance: part.instance,
            width_mm: part.width_mm,
            height_mm: part.height_mm,
            reason: reason.to_string(),
        })
    };

    let chosen = match (algorithm, nested_plan) {
        (VacuumAlgorithm::Standard, Some(nested)) if nested_wins => nested,
        (VacuumAlgorithm::Standard, _) => row_placement_plan(row_plan),
        (VacuumAlgorithm::MinFilm, nested_plan) => {
            // The standard pick stays the incumbent: an alternative replaces it
            // only when it is strictly better by sheets and film, so the film
            // algorithm never uses more sheets than the standard one.
            let film = FilmMeter::new(stock.width_mm, stock.height_mm, trim);
            let (mut chosen, other) = match nested_plan {
                Some(nested) if nested_wins => (nested, Some(row_placement_plan(row_plan))),
                nested => (row_placement_plan(row_plan), nested),
            };
            // Run the same final pass as Standard, including recovery of
            // pending copies. A complete standard plan must participate even
            // if the row planner initially exceeded the available stock.
            let standard = if min_film_search_enabled(remaining.len()) {
                let mut request = req.clone();
                if let Some(v) = request.params.vacuum.as_mut() {
                    v.algorithm = Some(VacuumAlgorithm::Standard);
                }
                let missing =
                    leftovers(chosen.loads.len(), chosen.remaining.clone()).collect::<Vec<_>>();
                crate::packing::finish(
                    &request,
                    &as_sheets(chosen.loads.clone()),
                    Some(chosen_direction),
                    &missing,
                )
                .map(|refined| {
                    let mut pending = chosen.remaining.clone();
                    pending.retain(|p| {
                        !refined
                            .iter()
                            .flat_map(|s| &s.placements)
                            .any(|a| a.item_id == p.item_id && a.instance == p.instance)
                    });
                    VacuumPlacementPlan {
                        loads: refined.into_iter().map(|s| s.placements).collect(),
                        remaining: pending,
                        strategy: "width_first_nested",
                    }
                })
            } else {
                None
            };
            let search = min_film_search_enabled(remaining.len())
                .then(|| {
                    build_min_film_plan(
                        &remaining,
                        chosen_direction,
                        usable_width,
                        usable_height,
                        gap_mm,
                        max_sheets,
                        &film,
                    )
                })
                .flatten();
            for alternative in other.into_iter().chain(search) {
                if film_plan_is_better(&alternative, &chosen, &film) {
                    chosen = alternative;
                }
            }
            if let Some(mut plan) = standard {
                // In a stock shortage, different partial picks may cover
                // different copies. Never displace a copy already selected
                // by the original film planner just to change the bill.
                let retains_pick = plan.remaining.iter().all(|p| {
                    chosen
                        .remaining
                        .iter()
                        .any(|q| p.item_id == q.item_id && p.instance == q.instance)
                });
                if retains_pick && film_plan_is_better(&plan, &chosen, &film) {
                    for load in &mut plan.loads {
                        sort_nested_placements(load, chosen_direction);
                    }
                    chosen = plan;
                }
            }
            chosen
        }
    };
    let (strategy, remaining, placement_loads) = (chosen.strategy, chosen.remaining, chosen.loads);
    let solutions = as_sheets(placement_loads);
    unplaced_items.extend(leftovers(solutions.len(), remaining));

    let (strategy, solutions) =
        match crate::packing::finish(req, &solutions, Some(chosen_direction), &unplaced_items) {
            Some(mut refined) => {
                let missing = unplaced_items.len();
                crate::packing::remove_recovered(&mut unplaced_items, &refined);
                for sheet in &mut refined {
                    sort_nested_placements(&mut sheet.placements, chosen_direction);
                }
                let method = if algorithm == VacuumAlgorithm::MinFilm {
                    "min_film_search"
                } else if requested_direction != VacuumDirection::Optimal
                    && solutions.len() == refined.len()
                    && unplaced_items.len() == missing
                {
                    // Only the order inside and between complete rows changed.
                    strategy
                } else {
                    "width_first_nested"
                };
                (method, refined)
            }
            None => (strategy, solutions),
        };

    let telemetry = vacuum_telemetry(
        &solutions,
        &unplaced_items,
        chosen_direction,
        strategy,
        usable_width,
        usable_height,
    );

    Ok(VacuumLayoutResult {
        solutions,
        unplaced_items,
        telemetry,
    })
}

fn physical_width_axis(stock_width: f64, stock_height: f64) -> VacuumDirection {
    if stock_width <= stock_height {
        VacuumDirection::Width
    } else {
        VacuumDirection::Height
    }
}

fn nested_width_first_enabled(part_count: usize) -> bool {
    part_count <= MAX_NESTED_WIDTH_FIRST_PARTS
}

fn build_legacy_plan(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    max_sheets: u32,
) -> Option<VacuumPlan> {
    let mut remaining = parts.to_vec();
    let mut loads = Vec::new();
    let mut strategy: Option<&'static str> = None;
    let mut budget = VacuumSearchBudget::legacy();

    for _ in 0..max_sheets {
        if crate::admission::cancelled() {
            return None;
        }
        if remaining.is_empty() {
            break;
        }
        let Some(candidate) = choose_candidate(
            &remaining,
            usable_width,
            usable_height,
            gap_mm,
            axis,
            &mut budget,
        ) else {
            break;
        };
        if candidate.score.placed_count == 0 {
            break;
        }

        strategy = Some(match strategy {
            None => candidate.strategy,
            Some(previous) if previous == candidate.strategy => previous,
            Some(_) => "mixed",
        });
        let placed_seq = row_seqs(&candidate.rows);
        remaining = remove_placed_parts(remaining, &placed_seq, &mut budget)?;
        loads.push(candidate.rows);
    }

    if budget.exhausted {
        return None;
    }

    Some(VacuumPlan {
        axis,
        strategy: strategy.unwrap_or("none"),
        loads,
        remaining,
    })
}

fn build_width_first_plan(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    max_sheets: u32,
) -> Option<VacuumPlan> {
    let (primary_span, cross_span) = axis_spans(axis, usable_width, usable_height);
    let mut budget = VacuumSearchBudget::for_parts(parts.len());
    let mut seed_portfolio = (parts.len() > 256).then(|| VacuumSeedPortfolio::new(parts, axis));
    let mut remaining = parts.to_vec();
    let mut rows = Vec::new();

    while !remaining.is_empty() {
        if crate::admission::cancelled() {
            return None;
        }
        let row = best_width_first_row(
            &remaining,
            axis,
            primary_span,
            cross_span,
            gap_mm,
            &mut budget,
            seed_portfolio.as_mut(),
        )?;
        let placed_seq = row_seqs(std::slice::from_ref(&row));
        remaining = remove_placed_parts(remaining, &placed_seq, &mut budget)?;
        rows.push(row);
    }
    if budget.exhausted {
        return None;
    }

    let (loads, rejected) = pack_rows_best_fit(rows, cross_span, gap_mm, max_sheets, &mut budget)?;
    remaining.extend(rejected.into_iter().flat_map(|row| {
        row.parts
            .into_iter()
            .map(|row_part| row_part.part)
            .collect::<Vec<_>>()
    }));
    remaining.sort_by_key(|part| part.seq);

    Some(VacuumPlan {
        axis,
        strategy: "width_first_rows",
        loads,
        remaining,
    })
}

fn build_nested_width_first_plan(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    max_sheets: u32,
) -> Option<VacuumPlacementPlan> {
    if parts.is_empty() {
        return None;
    }
    let (primary_span, cross_span) = axis_spans(axis, usable_width, usable_height);
    let mut optimizer = Optimizer::new();
    if let Some(stop) = crate::admission::signal() {
        optimizer.set_ga_cancellation(stop);
    }
    optimizer
        .set_random_seed(1)
        .set_cut_width(vacuum_to_units(gap_mm)?)
        .add_stock_pieces(std::iter::once(StockPiece {
            width: vacuum_to_units(primary_span)?,
            length: vacuum_to_units(cross_span)?,
            pattern_direction: CutPatternDirection::None,
            price: 0,
            quantity: None,
        }));
    for (index, part) in parts.iter().enumerate() {
        optimizer.add_cut_pieces(std::iter::once(CutPiece {
            quantity: 1,
            external_id: Some(index),
            width: vacuum_to_units(primary_size(axis, part.width_mm, part.height_mm))?,
            length: vacuum_to_units(cross_size(axis, part.width_mm, part.height_mm))?,
            pattern_direction: CutPatternDirection::None,
            can_rotate: part.can_rotate,
        }));
    }

    let mut best: Option<VacuumPlacementPlan> = None;
    for solution in optimizer.build_nested_placements() {
        let mut seen = vec![false; parts.len()];
        let mut valid = true;
        let mut sheets = Vec::new();
        for stock in solution.stock_pieces {
            let mut placements = Vec::with_capacity(stock.cut_pieces.len());
            let mut indices = Vec::with_capacity(stock.cut_pieces.len());
            for cut_piece in stock.cut_pieces {
                let Some(index) = cut_piece.external_id else {
                    valid = false;
                    break;
                };
                let Some(part) = parts.get(index) else {
                    valid = false;
                    break;
                };
                if std::mem::replace(&mut seen[index], true) {
                    valid = false;
                    break;
                }
                indices.push(index);
                placements.push(nested_placement(&cut_piece, part, axis));
            }
            if !valid {
                break;
            }
            sort_nested_placements(&mut placements, axis);
            if !placement_load_is_valid(&placements, usable_width, usable_height, gap_mm) {
                valid = false;
                break;
            }
            sheets.push((placements, indices));
        }
        if !valid {
            continue;
        }

        sheets.sort_by(|(placements_a, _), (placements_b, _)| {
            placements_b
                .len()
                .cmp(&placements_a.len())
                .then_with(|| placement_area(placements_b).total_cmp(&placement_area(placements_a)))
                .then_with(|| {
                    placement_load_feed(placements_a, axis)
                        .total_cmp(&placement_load_feed(placements_b, axis))
                })
        });
        sheets.truncate(max_sheets as usize);

        seen.fill(false);
        for (_, indices) in &sheets {
            for &id in indices {
                seen[id] = true;
            }
        }
        let remaining = parts
            .iter()
            .zip(seen)
            .filter(|(_, placed)| !placed)
            .map(|(part, _)| part.clone())
            .collect();
        let candidate = VacuumPlacementPlan {
            strategy: "width_first_nested",
            loads: sheets
                .into_iter()
                .map(|(placements, _)| placements)
                .collect(),
            remaining,
        };
        if best
            .as_ref()
            .map(|current| placement_plan_is_better(&candidate, current, axis))
            .unwrap_or(true)
        {
            best = Some(candidate);
        }
    }
    best
}

fn nested_placement(
    cut_piece: &cut_optimizer_2d::ResultCutPiece,
    part: &VacuumPart,
    axis: VacuumDirection,
) -> Placement {
    let primary_pos = vacuum_from_units(cut_piece.x);
    let cross_pos = vacuum_from_units(cut_piece.y);
    let primary_size_mm = vacuum_from_units(cut_piece.width);
    let cross_size_mm = vacuum_from_units(cut_piece.length);
    let (x_mm, y_mm, width_mm, height_mm) = match axis {
        VacuumDirection::Width => (primary_pos, cross_pos, primary_size_mm, cross_size_mm),
        VacuumDirection::Height => (cross_pos, primary_pos, cross_size_mm, primary_size_mm),
        VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
    };
    Placement {
        item_id: part.item_id.clone(),
        instance: part.instance,
        x_mm,
        y_mm,
        width_mm,
        height_mm,
        rotated: cut_piece.is_rotated,
        pattern_direction: part.pattern_direction,
    }
}

fn sort_nested_placements(placements: &mut [Placement], axis: VacuumDirection) {
    placements.sort_by(|a, b| {
        let (a_cross, a_primary) = placement_axes(a, axis);
        let (b_cross, b_primary) = placement_axes(b, axis);
        a_cross
            .total_cmp(&b_cross)
            .then_with(|| a_primary.total_cmp(&b_primary))
            .then_with(|| a.item_id.cmp(&b.item_id))
            .then_with(|| a.instance.cmp(&b.instance))
    });
}

fn placement_axes(placement: &Placement, axis: VacuumDirection) -> (f64, f64) {
    match axis {
        VacuumDirection::Width => (placement.y_mm, placement.x_mm),
        VacuumDirection::Height => (placement.x_mm, placement.y_mm),
        VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
    }
}

fn placement_load_is_valid(
    placements: &[Placement],
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
) -> bool {
    crate::packing::valid_load(placements, usable_width, usable_height, gap_mm)
}

fn placement_plan_is_better(
    candidate: &VacuumPlacementPlan,
    current: &VacuumPlacementPlan,
    axis: VacuumDirection,
) -> bool {
    let candidate_placed = placement_plan_placed_count(candidate);
    let current_placed = placement_plan_placed_count(current);
    if candidate_placed != current_placed {
        return candidate_placed > current_placed;
    }
    if candidate.remaining.len() != current.remaining.len() {
        return candidate.remaining.len() < current.remaining.len();
    }
    if candidate.loads.len() != current.loads.len() {
        return candidate.loads.len() < current.loads.len();
    }
    let candidate_feed = placement_plan_feed(candidate, axis);
    let current_feed = placement_plan_feed(current, axis);
    if !nearly_eq(candidate_feed, current_feed) {
        return candidate_feed < current_feed;
    }
    placement_plan_primary_fill(candidate, axis) > placement_plan_primary_fill(current, axis) + EPS
}

fn nested_plan_is_better(
    nested: &VacuumPlacementPlan,
    rows: &VacuumPlan,
    axis: VacuumDirection,
    gap_mm: f64,
) -> bool {
    let nested_placed = placement_plan_placed_count(nested);
    let row_placed = plan_placed_count(rows);
    if nested_placed != row_placed {
        return nested_placed > row_placed;
    }
    if nested.remaining.len() != rows.remaining.len() {
        return nested.remaining.len() < rows.remaining.len();
    }
    if nested.loads.len() != rows.loads.len() {
        return nested.loads.len() < rows.loads.len();
    }
    let nested_feed = placement_plan_feed(nested, axis);
    let row_feed = plan_feed_used(rows, gap_mm);
    if !nearly_eq(nested_feed, row_feed) {
        return nested_feed < row_feed;
    }
    placement_plan_primary_fill(nested, axis) > plan_primary_fill(rows, gap_mm) + EPS
}

#[derive(Clone, Copy)]
pub(crate) struct FilmMeter {
    long_is_y: bool,
    origin_mm: f64,
}

impl FilmMeter {
    pub(crate) fn new(stock_width: f64, stock_height: f64, trim: Trim) -> Self {
        let long_is_y = stock_height >= stock_width;
        Self {
            long_is_y,
            origin_mm: if long_is_y { trim.top } else { trim.left },
        }
    }

    fn load_end(&self, placements: &[Placement]) -> f64 {
        placements
            .iter()
            .map(|placement| {
                if self.long_is_y {
                    placement.y_mm + placement.height_mm
                } else {
                    placement.x_mm + placement.width_mm
                }
            })
            .fold(0.0, f64::max)
    }

    pub(crate) fn lengths_before_marks(&self) -> [f64; 2] {
        VACUUM_FILM_MARKS_MM.map(|mark| (mark - self.origin_mm).max(0.0))
    }

    pub(crate) fn marks_passed(&self, end_mm: f64) -> usize {
        VACUUM_FILM_MARKS_MM
            .iter()
            .filter(|&&mark| self.origin_mm + end_mm > mark + VACUUM_FILM_MARK_EPS)
            .count()
    }
}

/// (placed parts, sheets, film marks passed, occupied length along the film).
type FilmScore = (usize, usize, usize, f64);

fn film_score(loads: &[Vec<Placement>], film: &FilmMeter) -> FilmScore {
    let mut placed = 0;
    let mut sheets = 0;
    let mut marks = 0;
    let mut length = 0.0;
    for load in loads.iter().filter(|load| !load.is_empty()) {
        let end = film.load_end(load);
        placed += load.len();
        sheets += 1;
        marks += film.marks_passed(end);
        length += end;
    }
    (placed, sheets, marks, length)
}

fn film_score_is_better(candidate: FilmScore, current: FilmScore) -> bool {
    if candidate.0 != current.0 {
        return candidate.0 > current.0;
    }
    if candidate.1 != current.1 {
        return candidate.1 < current.1;
    }
    if candidate.2 != current.2 {
        return candidate.2 < current.2;
    }
    candidate.3 + 1.0e-6 < current.3
}

fn film_plan_is_better(
    candidate: &VacuumPlacementPlan,
    current: &VacuumPlacementPlan,
    film: &FilmMeter,
) -> bool {
    film_score_is_better(
        film_score(&candidate.loads, film),
        film_score(&current.loads, film),
    )
}

fn min_film_search_enabled(part_count: usize) -> bool {
    part_count <= MAX_MIN_FILM_PARTS
}

/// A part in film coordinates: `along` runs with the film (long stock side),
/// `across` spans the table width.
#[derive(Clone, Copy)]
struct FilmRect {
    along: f64,
    across: f64,
    along_size: f64,
    across_size: f64,
}

#[derive(Clone)]
struct FilmPacked {
    part_index: usize,
    rect: FilmRect,
    rotated: bool,
}

/// Usable span of one table in film coordinates.
#[derive(Clone, Copy)]
struct FilmTable {
    along: f64,
    across: f64,
    gap_mm: f64,
}

/// Both orientations have the same possible origins. Sort the edges
/// once per sheet and keep the scratch buffers for the next part.
#[derive(Default)]
struct FilmSites {
    alongs: Vec<f64>,
    acrosses: Vec<f64>,
}

impl FilmSites {
    fn reset(&mut self, sheet: &[FilmPacked], gap_mm: f64) {
        let (alongs, acrosses) = (&mut self.alongs, &mut self.acrosses);
        alongs.clear();
        acrosses.clear();
        alongs.push(0.0);
        acrosses.push(0.0);
        for packed in sheet {
            alongs.push(packed.rect.along + packed.rect.along_size + gap_mm);
            acrosses.push(packed.rect.across + packed.rect.across_size + gap_mm);
        }
        alongs.sort_by(f64::total_cmp);
        alongs.dedup_by(|a, b| (*a - *b).abs() <= EPS);
        acrosses.sort_by(f64::total_cmp);
        acrosses.dedup_by(|a, b| (*a - *b).abs() <= EPS);
    }

    /// Bottom-left position closest to the film start, or None when the part does
    /// not fit or the probe budget is spent (the caller checks `probes`).
    /// `probes` counts clearance checks against placed parts.
    fn bottom_left(
        &self,
        sheet: &[FilmPacked],
        along_size: f64,
        across_size: f64,
        table: FilmTable,
        probes: &mut usize,
    ) -> Option<(f64, f64)> {
        let gap_mm = table.gap_mm;
        for &along in &self.alongs {
            if along + along_size > table.along + EPS {
                break;
            }
            for &across in &self.acrosses {
                if across + across_size > table.across + EPS {
                    break;
                }
                if *probes + sheet.len() > MIN_FILM_PROBES {
                    *probes = MIN_FILM_PROBES + 1;
                    return None;
                }
                *probes += sheet.len();
                let clear = sheet.iter().all(|packed| {
                    let other = packed.rect;
                    along + along_size + gap_mm <= other.along + EPS
                        || other.along + other.along_size + gap_mm <= along + EPS
                        || across + across_size + gap_mm <= other.across + EPS
                        || other.across + other.across_size + gap_mm <= across + EPS
                });
                if clear {
                    return Some((along, across));
                }
            }
        }
        None
    }
}

#[derive(Default)]
struct FilmPage {
    parts: Vec<FilmPacked>,
    sites: FilmSites,
    sites_current: bool,
}

#[derive(Default)]
struct FilmWorkspace {
    pages: Vec<FilmPage>,
    unplaced: Vec<usize>,
    probes: usize,
    complete_in: Option<usize>,
}

/// Pack in order at the first available bottom-left site. Reuse the
/// allocation for each sheet across trials. None means the probe limit
/// was reached or this order already lost to a complete packing.
fn pack_film_order(
    parts: &[VacuumPart],
    order: &[usize],
    film: &FilmMeter,
    table: FilmTable,
    max_sheets: u32,
    work: &mut FilmWorkspace,
) -> Option<FilmScore> {
    work.unplaced.clear();
    let mut active = 0;
    let limit = work.complete_in.unwrap_or(max_sheets as usize);
    for &part_index in order {
        let part = &parts[part_index];
        let rotate = part.can_rotate && !nearly_eq(part.width_mm, part.height_mm);
        let mut placed = false;
        // The extra slot is a fresh sheet if inventory still permits it.
        let candidates = (active + 1).min(limit);
        for sheet_index in 0..candidates {
            if sheet_index == active {
                if active == work.pages.len() {
                    work.pages.push(FilmPage::default());
                }
                work.pages[active].parts.clear();
                work.pages[active].sites_current = false;
                active += 1;
            }
            let page = &mut work.pages[sheet_index];
            let mut best: Option<(FilmRect, bool)> = None;
            // Many consecutive pieces retry the same nearly full
            // sheets. Only a successful placement changes their sites.
            if !page.sites_current {
                page.sites.reset(&page.parts, table.gap_mm);
                page.sites_current = true;
            }
            for rotated in [false, true] {
                if rotated && !rotate {
                    continue;
                }
                let (width_mm, height_mm) = oriented_size(part, rotated);
                let (along_size, across_size) = if film.long_is_y {
                    (height_mm, width_mm)
                } else {
                    (width_mm, height_mm)
                };
                let Some((along, across)) = page.sites.bottom_left(
                    &page.parts,
                    along_size,
                    across_size,
                    table,
                    &mut work.probes,
                ) else {
                    if work.probes > MIN_FILM_PROBES {
                        return None;
                    }
                    continue;
                };
                let rect = FilmRect {
                    along,
                    across,
                    along_size,
                    across_size,
                };
                let better = best.is_none_or(|(current, _)| {
                    (rect.along + rect.along_size, rect.across)
                        < (current.along + current.along_size, current.across)
                });
                if better {
                    best = Some((rect, rotated));
                }
            }
            if let Some((rect, rotated)) = best {
                page.sites_current = false;
                page.parts.push(FilmPacked {
                    part_index,
                    rect,
                    rotated,
                });
                placed = true;
                break;
            }
            if page.parts.is_empty() {
                active -= 1;
                break;
            }
        }
        if !placed {
            if work.complete_in.is_some() {
                return None;
            }
            work.unplaced.push(part_index);
        }
    }
    Some(film_packed_score(&work.pages[..active], film))
}

fn film_packed_score(sheets: &[FilmPage], film: &FilmMeter) -> FilmScore {
    let mut placed = 0;
    let mut marks = 0;
    let mut length = 0.0;
    for sheet in sheets {
        let end = sheet
            .parts
            .iter()
            .map(|packed| packed.rect.along + packed.rect.along_size)
            .fold(0.0, f64::max);
        placed += sheet.parts.len();
        marks += film.marks_passed(end);
        length += end;
    }
    (placed, sheets.len(), marks, length)
}

/// Deterministic xorshift64*, enough to shuffle part orders reproducibly.
struct FilmRng(u64);

impl FilmRng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }
}

fn build_min_film_plan(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    max_sheets: u32,
    film: &FilmMeter,
) -> Option<VacuumPlacementPlan> {
    if parts.is_empty() {
        return None;
    }
    let along_size = |part: &VacuumPart| {
        if film.long_is_y {
            part.height_mm
        } else {
            part.width_mm
        }
    };
    let across_size = |part: &VacuumPart| {
        if film.long_is_y {
            part.width_mm
        } else {
            part.height_mm
        }
    };
    let by_key = |key: &dyn Fn(&VacuumPart) -> f64| {
        let mut order = (0..parts.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| key(&parts[b]).total_cmp(&key(&parts[a])).then(a.cmp(&b)));
        order
    };
    let seeded_orders = [
        by_key(&|part| along_size(part)),
        by_key(&|part| part.width_mm * part.height_mm),
        by_key(&|part| across_size(part)),
        by_key(&|part| part.width_mm.max(part.height_mm)),
    ];

    // Equal pieces are interchangeable for the film score. Avoid running
    // the same order thousands of times on small or homogeneous batches.
    let mut shapes = Vec::new();
    let mut copies = Vec::new();
    let mut ids = Vec::new();
    let mut permutations = 1usize;
    for (i, p) in parts.iter().enumerate() {
        let shape = (p.width_mm, p.height_mm, p.can_rotate);
        let id = shapes.iter().position(|&s| s == shape).unwrap_or_else(|| {
            shapes.push(shape);
            copies.push(0);
            shapes.len() - 1
        });
        copies[id] += 1;
        ids.push(id as u8);
        permutations = permutations * (i + 1) / copies[id];
        if permutations >= MIN_FILM_ORDERS {
            break;
        }
    }
    let mut visited = HashSet::new();
    let mut rng = FilmRng(MIN_FILM_SEED);
    let table = FilmTable {
        along: if film.long_is_y {
            usable_height
        } else {
            usable_width
        },
        across: if film.long_is_y {
            usable_width
        } else {
            usable_height
        },
        gap_mm,
    };
    let mut work = FilmWorkspace::default();
    let mut best: Option<FilmScore> = None;
    let mut sheets = Vec::new();
    let mut unplaced = Vec::new();
    let mut order = Vec::with_capacity(parts.len());
    let mut jitter = Vec::with_capacity(parts.len());
    for attempt in 0..MIN_FILM_ORDERS {
        if crate::admission::cancelled() {
            return None;
        }
        order.clear();
        if let Some(seed) = seeded_orders.get(attempt) {
            order.extend_from_slice(seed);
        } else if attempt % 3 == 0 {
            jitter.clear();
            jitter.extend(
                parts
                    .iter()
                    .map(|p| along_size(p) * (0.7 + 0.6 * rng.unit())),
            );
            order.extend(0..parts.len());
            order.sort_unstable_by(|&a, &b| jitter[b].total_cmp(&jitter[a]).then(a.cmp(&b)));
        } else {
            order.extend(0..parts.len());
            for index in (1..order.len()).rev() {
                order.swap(index, rng.below(index + 1));
            }
        }
        if permutations < MIN_FILM_ORDERS {
            if visited.len() == permutations {
                break;
            }
            if !visited.insert(order.iter().map(|&i| ids[i]).collect::<Vec<_>>()) {
                continue;
            }
        }
        let Some(score) = pack_film_order(parts, &order, film, table, max_sheets, &mut work) else {
            if work.probes > MIN_FILM_PROBES {
                break;
            }
            continue;
        };
        if best.is_none_or(|old| film_score_is_better(score, old)) {
            best = Some(score);
            if score.0 == parts.len() {
                work.complete_in = Some(score.1);
            }
            sheets = work.pages[..score.1]
                .iter()
                .map(|p| p.parts.clone())
                .collect();
            unplaced.clone_from(&work.unplaced);
        }
    }
    best?;
    let loads = sheets
        .into_iter()
        .map(|sheet| {
            let mut placements = sheet
                .into_iter()
                .map(|packed| {
                    let part = &parts[packed.part_index];
                    let rect = packed.rect;
                    let (x_mm, y_mm, width_mm, height_mm) = if film.long_is_y {
                        (rect.across, rect.along, rect.across_size, rect.along_size)
                    } else {
                        (rect.along, rect.across, rect.along_size, rect.across_size)
                    };
                    Placement {
                        item_id: part.item_id.clone(),
                        instance: part.instance,
                        x_mm,
                        y_mm,
                        width_mm,
                        height_mm,
                        rotated: packed.rotated,
                        pattern_direction: part.pattern_direction,
                    }
                })
                .collect::<Vec<_>>();
            sort_nested_placements(&mut placements, axis);
            placements
        })
        .collect::<Vec<_>>();
    if !loads
        .iter()
        .all(|load| placement_load_is_valid(load, usable_width, usable_height, gap_mm))
    {
        return None;
    }
    Some(VacuumPlacementPlan {
        strategy: "min_film_search",
        loads,
        remaining: unplaced.into_iter().map(|index| parts[index].clone()).collect(),
    })
}

fn placement_plan_placed_count(plan: &VacuumPlacementPlan) -> usize {
    plan.loads.iter().map(Vec::len).sum()
}

fn placement_plan_feed(plan: &VacuumPlacementPlan, axis: VacuumDirection) -> f64 {
    plan.loads
        .iter()
        .map(|load| placement_load_feed(load, axis))
        .sum()
}

fn placement_load_feed(placements: &[Placement], axis: VacuumDirection) -> f64 {
    placements
        .iter()
        .map(|placement| match axis {
            VacuumDirection::Width => placement.y_mm + placement.height_mm,
            VacuumDirection::Height => placement.x_mm + placement.width_mm,
            VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
        })
        .fold(0.0, f64::max)
}

fn placement_plan_primary_fill(plan: &VacuumPlacementPlan, axis: VacuumDirection) -> f64 {
    plan.loads
        .iter()
        .map(|load| {
            load.iter()
                .map(|placement| match axis {
                    VacuumDirection::Width => placement.x_mm + placement.width_mm,
                    VacuumDirection::Height => placement.y_mm + placement.height_mm,
                    VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
                })
                .fold(0.0, f64::max)
        })
        .sum()
}

fn placement_area(placements: &[Placement]) -> f64 {
    placements
        .iter()
        .map(|placement| placement.width_mm * placement.height_mm)
        .sum()
}

fn vacuum_to_units(value_mm: f64) -> Option<usize> {
    let scaled = value_mm * VACUUM_SCALE;
    (scaled.is_finite() && scaled >= 0.0 && scaled <= usize::MAX as f64)
        .then_some(scaled.round() as usize)
}

fn vacuum_from_units(value: usize) -> f64 {
    value as f64 / VACUUM_SCALE
}

fn best_width_first_row(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    primary_span: f64,
    cross_span: f64,
    gap_mm: f64,
    budget: &mut VacuumSearchBudget,
    seed_portfolio: Option<&mut VacuumSeedPortfolio>,
) -> Option<VacuumRow> {
    let seed_indices = match seed_portfolio {
        Some(portfolio) => portfolio.seed_indices(parts, budget)?,
        None => (0..parts.len()).collect(),
    };
    let mut best: Option<VacuumRow> = None;

    for seed_idx in seed_indices {
        if crate::admission::cancelled() {
            return None;
        }
        for rotated in [false, true] {
            let seed = &parts[seed_idx];
            if rotated && !seed.can_rotate {
                continue;
            }
            let (width_mm, height_mm) = oriented_size(seed, rotated);
            if primary_size(axis, width_mm, height_mm) > primary_span + EPS
                || cross_size(axis, width_mm, height_mm) > cross_span + EPS
            {
                continue;
            }
            if !budget.probe() {
                return None;
            }

            let candidate = build_width_first_row_from_seed(
                parts,
                seed_idx,
                rotated,
                axis,
                primary_span,
                gap_mm,
                budget,
            )?;
            if best
                .as_ref()
                .map(|current| width_first_row_is_better(&candidate, current, axis, gap_mm))
                .unwrap_or(true)
            {
                best = Some(candidate);
            }
        }
    }
    best
}

fn build_width_first_row_from_seed(
    parts: &[VacuumPart],
    seed_idx: usize,
    seed_rotated: bool,
    axis: VacuumDirection,
    primary_span: f64,
    gap_mm: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<VacuumRow> {
    let seed = &parts[seed_idx];
    let (width_mm, height_mm) = oriented_size(seed, seed_rotated);
    let mut row = VacuumRow {
        cross_size_mm: cross_size(axis, width_mm, height_mm),
        parts: vec![RowPart {
            part: seed.clone(),
            width_mm,
            height_mm,
            rotated: seed_rotated,
        }],
    };
    let mut primary_used = primary_size(axis, width_mm, height_mm);
    // This row holds the parts slice fixed. Indexing it directly avoids
    // hashing a sequence number at every two-part lookahead probe.
    let mut selected = vec![false; parts.len()];
    selected[seed_idx] = true;

    loop {
        let primary_remaining = primary_span - primary_used - gap_mm;
        if primary_remaining <= EPS {
            break;
        }
        let next = best_width_first_next(
            parts,
            &selected,
            axis,
            primary_remaining,
            row.cross_size_mm,
            gap_mm,
            budget,
        )?;
        let Some((index, row_part)) = next else {
            break;
        };
        primary_used += gap_mm + primary_size(axis, row_part.width_mm, row_part.height_mm);
        selected[index] = true;
        row.parts.push(row_part);
    }
    Some(row)
}

fn best_width_first_next(
    parts: &[VacuumPart],
    selected: &[bool],
    axis: VacuumDirection,
    primary_remaining: f64,
    row_cross_size: f64,
    gap_mm: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<Option<(usize, RowPart)>> {
    let mut best: Option<(usize, RowPart, f64)> = None;
    for (idx, part) in parts.iter().enumerate() {
        if !budget.probe() {
            return None;
        }
        if selected[idx] {
            continue;
        }
        for rotated in [false, true] {
            if rotated && !part.can_rotate {
                continue;
            }
            let (width_mm, height_mm) = oriented_size(part, rotated);
            let primary = primary_size(axis, width_mm, height_mm);
            let cross = cross_size(axis, width_mm, height_mm);
            if primary > primary_remaining + EPS || cross > row_cross_size + EPS {
                continue;
            }
            let second_span = primary_remaining - primary - gap_mm;
            let lookahead = if second_span > EPS {
                best_lookahead_fill(
                    parts,
                    selected,
                    idx,
                    axis,
                    second_span,
                    row_cross_size,
                    budget,
                )?
            } else {
                0.0
            };
            let projected_fill = primary
                + if lookahead > 0.0 {
                    gap_mm + lookahead
                } else {
                    0.0
                };
            let replace = best
                .as_ref()
                .map(|(_, current, current_fill)| {
                    projected_fill > *current_fill + EPS
                        || nearly_eq(projected_fill, *current_fill)
                            && (primary
                                > primary_size(axis, current.width_mm, current.height_mm) + EPS
                                || nearly_eq(
                                    primary,
                                    primary_size(axis, current.width_mm, current.height_mm),
                                ) && (cross
                                    < cross_size(axis, current.width_mm, current.height_mm) - EPS
                                    || nearly_eq(
                                        cross,
                                        cross_size(axis, current.width_mm, current.height_mm),
                                    ) && part.seq < current.part.seq))
                })
                .unwrap_or(true);
            if replace {
                let candidate = RowPart {
                    part: part.clone(),
                    width_mm,
                    height_mm,
                    rotated,
                };
                best = Some((idx, candidate, projected_fill));
            }
        }
    }
    Some(best.map(|(idx, part, _)| (idx, part)))
}

fn best_lookahead_fill(
    parts: &[VacuumPart],
    selected: &[bool],
    excluded_idx: usize,
    axis: VacuumDirection,
    primary_limit: f64,
    cross_limit: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<f64> {
    let mut best = 0.0_f64;
    for (idx, part) in parts.iter().enumerate() {
        if !budget.probe() {
            return None;
        }
        if idx == excluded_idx || selected[idx] {
            continue;
        }
        for rotated in [false, true] {
            if rotated && !part.can_rotate {
                continue;
            }
            let (width_mm, height_mm) = oriented_size(part, rotated);
            let primary = primary_size(axis, width_mm, height_mm);
            let cross = cross_size(axis, width_mm, height_mm);
            if primary <= primary_limit + EPS && cross <= cross_limit + EPS {
                best = best.max(primary);
            }
        }
    }
    Some(best)
}

impl VacuumSeedPortfolio {
    fn new(parts: &[VacuumPart], axis: VacuumDirection) -> Self {
        let mut orders: [Vec<usize>; 6] = std::array::from_fn(|_| (0..parts.len()).collect());
        for (metric, order) in orders.iter_mut().enumerate() {
            order.sort_by(|&a, &b| seed_metric_order(a, b, parts, axis, metric));
            for idx in order {
                *idx = parts[*idx].seq;
            }
        }
        Self {
            orders,
            cursors: [0; 6],
            stable_order: parts.iter().map(|part| part.seq).collect(),
            stable_cursor: 0,
        }
    }

    fn seed_indices(
        &mut self,
        parts: &[VacuumPart],
        budget: &mut VacuumSearchBudget,
    ) -> Option<Vec<usize>> {
        let mut extremes: [Vec<usize>; 6] = std::array::from_fn(|_| Vec::new());
        for (metric, selected) in extremes.iter_mut().enumerate() {
            while self.cursors[metric] < self.orders[metric].len() {
                if !budget.probe() {
                    return None;
                }
                let seq = self.orders[metric][self.cursors[metric]];
                if part_index_by_seq(parts, seq).is_some() {
                    break;
                }
                self.cursors[metric] += 1;
            }

            let mut position = self.cursors[metric];
            while position < self.orders[metric].len() && selected.len() < EXTREME_SEEDS_PER_METRIC
            {
                if !budget.probe() {
                    return None;
                }
                let seq = self.orders[metric][position];
                if let Some(idx) = part_index_by_seq(parts, seq) {
                    selected.push(idx);
                }
                position += 1;
            }
        }

        let mut seeds = Vec::with_capacity(MAX_WIDTH_FIRST_SEEDS);
        let mut seen = HashSet::new();
        for rank in 0..EXTREME_SEEDS_PER_METRIC {
            for selected in &extremes {
                if let Some(&idx) = selected.get(rank) {
                    if seen.insert(parts[idx].seq) {
                        seeds.push(idx);
                        if seeds.len() == MAX_WIDTH_FIRST_SEEDS {
                            return Some(seeds);
                        }
                    }
                }
            }
        }

        while self.stable_cursor < self.stable_order.len() {
            if !budget.probe() {
                return None;
            }
            let seq = self.stable_order[self.stable_cursor];
            if part_index_by_seq(parts, seq).is_some() {
                break;
            }
            self.stable_cursor += 1;
        }
        let mut position = self.stable_cursor;
        while position < self.stable_order.len() && seeds.len() < MAX_WIDTH_FIRST_SEEDS {
            if !budget.probe() {
                return None;
            }
            let seq = self.stable_order[position];
            if let Some(idx) = part_index_by_seq(parts, seq) {
                if seen.insert(seq) {
                    seeds.push(idx);
                }
            }
            position += 1;
        }
        Some(seeds)
    }
}

fn part_index_by_seq(parts: &[VacuumPart], seq: usize) -> Option<usize> {
    parts.binary_search_by_key(&seq, |part| part.seq).ok()
}

fn seed_metric_order(
    a: usize,
    b: usize,
    parts: &[VacuumPart],
    axis: VacuumDirection,
    metric: usize,
) -> std::cmp::Ordering {
    let primary_a = seed_primary_metric(&parts[a], axis);
    let primary_b = seed_primary_metric(&parts[b], axis);
    let cross_a = seed_cross_metric(&parts[a], axis);
    let cross_b = seed_cross_metric(&parts[b], axis);
    let area_a = parts[a].width_mm * parts[a].height_mm;
    let area_b = parts[b].width_mm * parts[b].height_mm;
    let order = match metric {
        0 => primary_a.total_cmp(&primary_b),
        1 => primary_b.total_cmp(&primary_a),
        2 => cross_a.total_cmp(&cross_b),
        3 => cross_b.total_cmp(&cross_a),
        4 => area_a.total_cmp(&area_b),
        5 => area_b.total_cmp(&area_a),
        _ => unreachable!("unknown vacuum seed metric"),
    };
    order.then_with(|| parts[a].seq.cmp(&parts[b].seq))
}

fn seed_primary_metric(part: &VacuumPart, axis: VacuumDirection) -> f64 {
    let unrotated = primary_size(axis, part.width_mm, part.height_mm);
    if part.can_rotate {
        unrotated.max(primary_size(axis, part.height_mm, part.width_mm))
    } else {
        unrotated
    }
}

fn seed_cross_metric(part: &VacuumPart, axis: VacuumDirection) -> f64 {
    let unrotated = cross_size(axis, part.width_mm, part.height_mm);
    if part.can_rotate {
        unrotated.max(cross_size(axis, part.height_mm, part.width_mm))
    } else {
        unrotated
    }
}

fn width_first_row_is_better(
    candidate: &VacuumRow,
    current: &VacuumRow,
    axis: VacuumDirection,
    gap_mm: f64,
) -> bool {
    let candidate_used = row_primary_used(candidate, axis, gap_mm);
    let current_used = row_primary_used(current, axis, gap_mm);
    candidate_used > current_used + EPS
        || nearly_eq(candidate_used, current_used)
            && (candidate.cross_size_mm < current.cross_size_mm - EPS
                || nearly_eq(candidate.cross_size_mm, current.cross_size_mm)
                    && (candidate.parts.len() > current.parts.len()
                        || candidate.parts.len() == current.parts.len()
                            && row_min_seq(candidate) < row_min_seq(current)))
}

fn pack_rows_best_fit(
    mut rows: Vec<VacuumRow>,
    cross_span: f64,
    gap_mm: f64,
    max_sheets: u32,
    budget: &mut VacuumSearchBudget,
) -> Option<(Vec<Vec<VacuumRow>>, Vec<VacuumRow>)> {
    rows.sort_by(|a, b| {
        b.cross_size_mm
            .total_cmp(&a.cross_size_mm)
            .then_with(|| row_min_seq(a).cmp(&row_min_seq(b)))
    });
    let mut loads: Vec<Vec<VacuumRow>> = Vec::new();
    let mut load_cross_used = Vec::new();
    let mut rejected = Vec::new();

    for row in rows {
        let mut best_load: Option<(usize, f64)> = None;
        for (idx, load) in loads.iter().enumerate() {
            if !budget.probe() {
                return None;
            }
            let used = load_cross_used[idx];
            let next_used = used + if load.is_empty() { 0.0 } else { gap_mm } + row.cross_size_mm;
            if next_used > cross_span + EPS {
                continue;
            }
            let remaining = cross_span - next_used;
            if best_load
                .map(|(_, best_remaining)| remaining < best_remaining)
                .unwrap_or(true)
            {
                best_load = Some((idx, remaining));
            }
        }

        if let Some((load_idx, _)) = best_load {
            load_cross_used[load_idx] += gap_mm + row.cross_size_mm;
            loads[load_idx].push(row);
        } else if loads.len() < max_sheets as usize {
            load_cross_used.push(row.cross_size_mm);
            loads.push(vec![row]);
        } else {
            rejected.push(row);
        }
    }

    for load in &mut loads {
        load.sort_by_key(row_min_seq);
    }
    loads.sort_by_key(|load| load.iter().map(row_min_seq).min().unwrap_or(usize::MAX));
    Some((loads, rejected))
}

fn plan_is_valid(
    plan: &VacuumPlan,
    original_parts: &[VacuumPart],
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
) -> bool {
    let expected = original_parts
        .iter()
        .map(|part| part.seq)
        .collect::<HashSet<_>>();
    let mut actual = HashSet::new();
    for load in &plan.loads {
        let placements = rows_to_placements(load, plan.axis, usable_width, usable_height, gap_mm);
        if placements.iter().any(|placement| {
            placement.x_mm < -EPS
                || placement.y_mm < -EPS
                || placement.x_mm + placement.width_mm > usable_width + EPS
                || placement.y_mm + placement.height_mm > usable_height + EPS
        }) {
            return false;
        }
        for seq in row_seqs(load) {
            if !actual.insert(seq) {
                return false;
            }
        }
    }
    for part in &plan.remaining {
        if !actual.insert(part.seq) {
            return false;
        }
    }
    actual == expected
}

fn width_first_plan_is_better(advanced: &VacuumPlan, baseline: &VacuumPlan, gap_mm: f64) -> bool {
    let advanced_placed = plan_placed_count(advanced);
    let baseline_placed = plan_placed_count(baseline);
    if advanced_placed < baseline_placed
        || advanced.remaining.len() > baseline.remaining.len()
        || advanced.loads.len() > baseline.loads.len()
    {
        return false;
    }
    if advanced_placed > baseline_placed
        || advanced.remaining.len() < baseline.remaining.len()
        || advanced.loads.len() < baseline.loads.len()
    {
        return true;
    }

    let advanced_feed = plan_feed_used(advanced, gap_mm);
    let baseline_feed = plan_feed_used(baseline, gap_mm);
    advanced_feed < baseline_feed - EPS
        || nearly_eq(advanced_feed, baseline_feed)
            && (plan_primary_fill(advanced, gap_mm) > plan_primary_fill(baseline, gap_mm) + EPS
                || nearly_eq(
                    plan_primary_fill(advanced, gap_mm),
                    plan_primary_fill(baseline, gap_mm),
                ) && plan_sequence(advanced) < plan_sequence(baseline))
}

fn plan_placed_count(plan: &VacuumPlan) -> usize {
    plan.loads
        .iter()
        .flat_map(|rows| rows.iter())
        .map(|row| row.parts.len())
        .sum()
}

fn plan_feed_used(plan: &VacuumPlan, gap_mm: f64) -> f64 {
    plan.loads
        .iter()
        .map(|rows| rows_cross_used(rows, gap_mm))
        .sum()
}

fn plan_primary_fill(plan: &VacuumPlan, gap_mm: f64) -> f64 {
    plan.loads
        .iter()
        .flat_map(|rows| rows.iter())
        .map(|row| row_primary_used(row, plan.axis, gap_mm))
        .sum()
}

fn plan_sequence(plan: &VacuumPlan) -> Vec<usize> {
    plan.loads
        .iter()
        .flat_map(|rows| rows.iter())
        .flat_map(|row| row.parts.iter().map(|part| part.part.seq))
        .collect()
}

fn row_primary_used(row: &VacuumRow, axis: VacuumDirection, gap_mm: f64) -> f64 {
    row.parts
        .iter()
        .map(|part| primary_size(axis, part.width_mm, part.height_mm))
        .sum::<f64>()
        + gap_mm * row.parts.len().saturating_sub(1) as f64
}

fn row_min_seq(row: &VacuumRow) -> usize {
    row.parts
        .iter()
        .map(|part| part.part.seq)
        .min()
        .unwrap_or(usize::MAX)
}

fn row_seqs(rows: &[VacuumRow]) -> HashSet<usize> {
    rows.iter()
        .flat_map(|row| row.parts.iter().map(|part| part.part.seq))
        .collect()
}

fn remove_placed_parts(
    parts: Vec<VacuumPart>,
    placed_seq: &HashSet<usize>,
    budget: &mut VacuumSearchBudget,
) -> Option<Vec<VacuumPart>> {
    let mut remaining = Vec::with_capacity(parts.len().saturating_sub(placed_seq.len()));
    for part in parts {
        if !budget.probe() {
            return None;
        }
        if !placed_seq.contains(&part.seq) {
            remaining.push(part);
        }
    }
    Some(remaining)
}

fn collect_vacuum_parts(
    req: &OptimizeRequest,
    usable_width: f64,
    usable_height: f64,
) -> (Vec<VacuumPart>, Vec<UnplacedItem>) {
    let mut parts = Vec::new();
    let mut unplaced = Vec::new();
    let mut seq = 0_usize;

    for (item, offset) in req.items_with_offsets() {
        let can_rotate =
            item.rotation == Rotation::Allow90 && item.pattern_direction == PatternDirection::None;
        for instance_idx in 0..item.qty {
            let part = VacuumPart {
                seq,
                item_id: item.id.clone(),
                instance: offset + instance_idx + 1,
                width_mm: item.width_mm,
                height_mm: item.height_mm,
                can_rotate,
                pattern_direction: item.pattern_direction,
            };
            seq += 1;

            if part_fits_table(&part, usable_width, usable_height) {
                parts.push(part);
            } else {
                unplaced.push(UnplacedItem {
                    item_id: item.id.clone(),
                    instance: offset + instance_idx + 1,
                    width_mm: item.width_mm,
                    height_mm: item.height_mm,
                    reason: "oversized".to_string(),
                });
            }
        }
    }

    (parts, unplaced)
}

fn part_fits_table(part: &VacuumPart, usable_width: f64, usable_height: f64) -> bool {
    part.width_mm <= usable_width + EPS && part.height_mm <= usable_height + EPS
        || part.can_rotate
            && part.height_mm <= usable_width + EPS
            && part.width_mm <= usable_height + EPS
}

fn choose_candidate(
    parts: &[VacuumPart],
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    requested_direction: VacuumDirection,
    budget: &mut VacuumSearchBudget,
) -> Option<VacuumCandidate> {
    let axes: &[VacuumDirection] = match requested_direction {
        VacuumDirection::Optimal => &[VacuumDirection::Width, VacuumDirection::Height],
        VacuumDirection::Width => &[VacuumDirection::Width],
        VacuumDirection::Height => &[VacuumDirection::Height],
    };

    let mut best: Option<VacuumCandidate> = None;
    for &axis in axes {
        if let Some(candidate) =
            pack_homogeneous(parts, axis, usable_width, usable_height, gap_mm, budget)
        {
            replace_if_better(&mut best, candidate);
        }
        if budget.exhausted {
            break;
        }
        for sorter in [
            VacuumSorter::Area,
            VacuumSorter::LongSide,
            VacuumSorter::ShortSide,
        ] {
            if let Some(candidate) = pack_general(
                parts,
                axis,
                usable_width,
                usable_height,
                gap_mm,
                sorter,
                budget,
            ) {
                replace_if_better(&mut best, candidate);
            }
            if budget.exhausted {
                break;
            }
        }
        if budget.exhausted {
            break;
        }
    }
    best
}

fn replace_if_better(best: &mut Option<VacuumCandidate>, candidate: VacuumCandidate) {
    if best
        .as_ref()
        .map(|current| score_better(candidate.score, current.score))
        .unwrap_or(true)
    {
        *best = Some(candidate);
    }
}

fn pack_homogeneous(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<VacuumCandidate> {
    let first = parts.first()?;
    if !parts.iter().all(|part| {
        nearly_eq(part.width_mm, first.width_mm)
            && nearly_eq(part.height_mm, first.height_mm)
            && part.can_rotate == first.can_rotate
    }) {
        return None;
    }

    let (primary_span, cross_span) = axis_spans(axis, usable_width, usable_height);
    let mut row_types = Vec::new();
    if let Some(row_type) = row_type_for(first, axis, false, primary_span, cross_span, gap_mm) {
        row_types.push(row_type);
    }
    if first.can_rotate && !nearly_eq(first.width_mm, first.height_mm) {
        if let Some(row_type) = row_type_for(first, axis, true, primary_span, cross_span, gap_mm) {
            row_types.push(row_type);
        }
    }
    if row_types.is_empty() {
        return None;
    }

    row_types.sort_by(|a, b| {
        b.capacity
            .cmp(&a.capacity)
            .then_with(|| b.cross_mm.total_cmp(&a.cross_mm))
    });

    let counts = best_homogeneous_row_counts(&row_types, parts.len(), cross_span, gap_mm, budget)?;
    let mut rows = Vec::new();
    let mut next_part = 0_usize;
    for (row_type, &row_count) in row_types.iter().zip(counts.iter()) {
        for _ in 0..row_count {
            if next_part >= parts.len() {
                break;
            }
            let take_count = row_type.capacity.min(parts.len() - next_part);
            if take_count == 0 {
                continue;
            }
            let row_parts = parts[next_part..next_part + take_count]
                .iter()
                .cloned()
                .map(|part| RowPart {
                    part,
                    width_mm: row_type.width_mm,
                    height_mm: row_type.height_mm,
                    rotated: row_type.rotated,
                })
                .collect();
            next_part += take_count;
            rows.push(VacuumRow {
                parts: row_parts,
                cross_size_mm: row_type.cross_mm,
            });
        }
    }

    candidate_from_rows(
        axis,
        "homogeneous",
        rows,
        parts.len(),
        usable_width,
        usable_height,
        gap_mm,
        true,
    )
}

fn row_type_for(
    part: &VacuumPart,
    axis: VacuumDirection,
    rotated: bool,
    primary_span: f64,
    cross_span: f64,
    gap_mm: f64,
) -> Option<RowType> {
    let (width_mm, height_mm) = oriented_size(part, rotated);
    let primary_mm = primary_size(axis, width_mm, height_mm);
    let cross_mm = cross_size(axis, width_mm, height_mm);
    if primary_mm > primary_span + EPS || cross_mm > cross_span + EPS {
        return None;
    }
    let capacity = max_count_in_span(primary_span, primary_mm, gap_mm);
    let max_rows = max_count_in_span(cross_span, cross_mm, gap_mm);
    (capacity > 0 && max_rows > 0).then_some(RowType {
        cross_mm,
        width_mm,
        height_mm,
        rotated,
        capacity,
        max_rows,
    })
}

fn best_homogeneous_row_counts(
    row_types: &[RowType],
    requested_count: usize,
    cross_span: f64,
    gap_mm: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<Vec<usize>> {
    let mut best_counts: Option<Vec<usize>> = None;
    let mut best_key: Option<(usize, usize, usize, usize)> = None;

    let mut visit = |counts: Vec<usize>| {
        let rows_total: usize = counts.iter().sum();
        if rows_total == 0 {
            return;
        }
        let capacity_total =
            counts
                .iter()
                .zip(row_types.iter())
                .fold(0_usize, |total, (count, row_type)| {
                    total.saturating_add(count.saturating_mul(row_type.capacity))
                });
        let placed = capacity_total.min(requested_count);
        if placed == 0 {
            return;
        }
        let cross_used: f64 = counts
            .iter()
            .zip(row_types.iter())
            .map(|(count, row_type)| *count as f64 * row_type.cross_mm)
            .sum::<f64>()
            + if rows_total > 1 {
                gap_mm * (rows_total - 1) as f64
            } else {
                0.0
            };
        if cross_used > cross_span + EPS {
            return;
        }
        let cross_key = ((cross_used / cross_span.max(EPS)) * 1_000_000.0).round() as usize;
        let over_capacity = capacity_total.saturating_sub(requested_count);
        let key = (
            placed,
            usize::MAX - over_capacity,
            usize::MAX - rows_total,
            usize::MAX - cross_key,
        );
        if best_key.map(|current| key > current).unwrap_or(true) {
            best_key = Some(key);
            best_counts = Some(counts);
        }
    };

    match row_types {
        [a] => {
            let a_limit = a.max_rows.min(requested_count);
            for a_count in 1..=a_limit {
                if !budget.probe() {
                    return None;
                }
                visit(vec![a_count]);
            }
        }
        [a, b] => {
            let a_limit = a.max_rows.min(requested_count);
            let b_limit = b.max_rows.min(requested_count);
            let combinations = a_limit
                .saturating_add(1)
                .saturating_mul(b_limit.saturating_add(1));
            if combinations > MAX_HOMOGENEOUS_COMBINATIONS {
                return None;
            }
            for a_count in 0..=a_limit {
                for b_count in 0..=b_limit {
                    if !budget.probe() {
                        return None;
                    }
                    visit(vec![a_count, b_count]);
                }
            }
        }
        _ => {}
    }

    best_counts
}

fn pack_general(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    sorter: VacuumSorter,
    budget: &mut VacuumSearchBudget,
) -> Option<VacuumCandidate> {
    let (primary_span, cross_span) = axis_spans(axis, usable_width, usable_height);
    let mut remaining = parts.to_vec();
    sort_parts(&mut remaining, sorter);

    let mut rows = Vec::new();
    loop {
        if remaining.is_empty() {
            break;
        }
        let cross_used = rows_cross_used(&rows, gap_mm);
        let cross_remaining = if rows.is_empty() {
            cross_span
        } else {
            cross_span - cross_used - gap_mm
        };
        if cross_remaining <= EPS {
            break;
        }

        let Some((seed_idx, seed_part)) =
            find_seed_part(&remaining, axis, primary_span, cross_remaining, budget)
        else {
            break;
        };

        remaining.remove(seed_idx);
        let mut row = VacuumRow {
            cross_size_mm: cross_size(axis, seed_part.width_mm, seed_part.height_mm),
            parts: vec![seed_part],
        };
        let mut primary_used = row
            .parts
            .iter()
            .map(|part| primary_size(axis, part.width_mm, part.height_mm))
            .sum::<f64>();

        loop {
            let remaining_primary = primary_span - primary_used - gap_mm;
            if remaining_primary <= EPS {
                break;
            }
            let Some((idx, row_part)) = find_next_row_part(
                &remaining,
                axis,
                remaining_primary,
                row.cross_size_mm,
                budget,
            ) else {
                break;
            };
            primary_used += gap_mm + primary_size(axis, row_part.width_mm, row_part.height_mm);
            remaining.remove(idx);
            row.parts.push(row_part);
        }

        rows.push(row);
    }
    if budget.exhausted {
        return None;
    }

    candidate_from_rows(
        axis,
        "general_shelf",
        rows,
        parts.len(),
        usable_width,
        usable_height,
        gap_mm,
        false,
    )
}

fn sort_parts(parts: &mut [VacuumPart], sorter: VacuumSorter) {
    match sorter {
        VacuumSorter::Area => {
            parts.sort_by(|a, b| (b.width_mm * b.height_mm).total_cmp(&(a.width_mm * a.height_mm)))
        }
        VacuumSorter::LongSide => parts.sort_by(|a, b| {
            b.width_mm
                .max(b.height_mm)
                .total_cmp(&a.width_mm.max(a.height_mm))
        }),
        VacuumSorter::ShortSide => parts.sort_by(|a, b| {
            b.width_mm
                .min(b.height_mm)
                .total_cmp(&a.width_mm.min(a.height_mm))
        }),
    }
}

fn find_seed_part(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    primary_span: f64,
    cross_remaining: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<(usize, RowPart)> {
    for (idx, part) in parts.iter().enumerate() {
        if !budget.probe() {
            return None;
        }
        if part.can_rotate && !budget.probe() {
            return None;
        }
        if let Some(row_part) = best_orientation(part, axis, primary_span, cross_remaining) {
            return Some((idx, row_part));
        }
    }
    None
}

fn find_next_row_part(
    parts: &[VacuumPart],
    axis: VacuumDirection,
    primary_remaining: f64,
    row_cross_size: f64,
    budget: &mut VacuumSearchBudget,
) -> Option<(usize, RowPart)> {
    for (idx, part) in parts.iter().enumerate() {
        if !budget.probe() {
            return None;
        }
        if part.can_rotate && !budget.probe() {
            return None;
        }
        if let Some(row_part) = best_orientation(part, axis, primary_remaining, row_cross_size) {
            return Some((idx, row_part));
        }
    }
    None
}

fn best_orientation(
    part: &VacuumPart,
    axis: VacuumDirection,
    primary_limit: f64,
    cross_limit: f64,
) -> Option<RowPart> {
    let mut best: Option<RowPart> = None;
    for rotated in [false, true] {
        if rotated && !part.can_rotate {
            continue;
        }
        let (width_mm, height_mm) = oriented_size(part, rotated);
        let primary = primary_size(axis, width_mm, height_mm);
        let cross = cross_size(axis, width_mm, height_mm);
        if primary > primary_limit + EPS || cross > cross_limit + EPS {
            continue;
        }
        let candidate = RowPart {
            part: part.clone(),
            width_mm,
            height_mm,
            rotated,
        };
        if best
            .as_ref()
            .map(|current| {
                primary > primary_size(axis, current.width_mm, current.height_mm) + EPS
                    || nearly_eq(
                        primary,
                        primary_size(axis, current.width_mm, current.height_mm),
                    ) && cross > cross_size(axis, current.width_mm, current.height_mm) + EPS
            })
            .unwrap_or(true)
        {
            best = Some(candidate);
        }
    }
    best
}

fn candidate_from_rows(
    axis: VacuumDirection,
    strategy: &'static str,
    rows: Vec<VacuumRow>,
    requested_count: usize,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
    homogeneous: bool,
) -> Option<VacuumCandidate> {
    let placed_count: usize = rows.iter().map(|row| row.parts.len()).sum();
    if placed_count == 0 {
        return None;
    }
    let placed_area = rows
        .iter()
        .flat_map(|row| &row.parts)
        .map(|part| part.width_mm * part.height_mm)
        .sum::<f64>();
    let bbox = used_bbox_for_rows(&rows, axis, usable_width, usable_height, gap_mm);
    let sheet_area = usable_width * usable_height;
    let coverage_ratio = if sheet_area > 0.0 {
        placed_area / sheet_area
    } else {
        0.0
    };
    let bbox_area_ratio = if sheet_area > 0.0 {
        (bbox.width_mm * bbox.height_mm) / sheet_area
    } else {
        0.0
    };
    let bbox_width_ratio = bbox.width_mm / usable_width.max(EPS);
    let bbox_height_ratio = bbox.height_mm / usable_height.max(EPS);
    let edge_offset = bbox.x_mm / usable_width.max(EPS) + bbox.y_mm / usable_height.max(EPS);

    Some(VacuumCandidate {
        strategy,
        rows,
        score: VacuumScore {
            placed_count,
            unplaced_count: requested_count.saturating_sub(placed_count),
            coverage_ratio,
            bbox_width_ratio,
            bbox_height_ratio,
            bbox_area_ratio,
            edge_offset,
            homogeneous,
        },
    })
}

fn score_better(candidate: VacuumScore, current: VacuumScore) -> bool {
    if candidate.placed_count != current.placed_count {
        return candidate.placed_count > current.placed_count;
    }
    if candidate.unplaced_count != current.unplaced_count {
        return candidate.unplaced_count < current.unplaced_count;
    }
    if (candidate.coverage_ratio - current.coverage_ratio).abs() > EPS {
        return candidate.coverage_ratio > current.coverage_ratio;
    }
    // Vacuum film has a fixed roll/table width. Once the same parts fit on a
    // load, material consumption is driven by occupied length, not by the
    // smallest two-dimensional bounding-box area. Prefer rows that fill the
    // available width and therefore finish sooner along the feed axis.
    if (candidate.bbox_height_ratio - current.bbox_height_ratio).abs() > EPS {
        return candidate.bbox_height_ratio < current.bbox_height_ratio;
    }
    if (candidate.bbox_width_ratio - current.bbox_width_ratio).abs() > EPS {
        return candidate.bbox_width_ratio > current.bbox_width_ratio;
    }
    if (candidate.bbox_area_ratio - current.bbox_area_ratio).abs() > EPS {
        return candidate.bbox_area_ratio < current.bbox_area_ratio;
    }
    if (candidate.edge_offset - current.edge_offset).abs() > EPS {
        return candidate.edge_offset < current.edge_offset;
    }
    candidate.homogeneous && !current.homogeneous
}

fn rows_to_placements(
    rows: &[VacuumRow],
    axis: VacuumDirection,
    _usable_width: f64,
    _usable_height: f64,
    gap_mm: f64,
) -> Vec<Placement> {
    let row_sizes = rows.iter().map(|row| row.cross_size_mm).collect::<Vec<_>>();
    let row_positions = compact_positions(&row_sizes, gap_mm);
    let mut placements = Vec::new();

    for (row, &cross_pos) in rows.iter().zip(row_positions.iter()) {
        let part_sizes = row
            .parts
            .iter()
            .map(|part| primary_size(axis, part.width_mm, part.height_mm))
            .collect::<Vec<_>>();
        let part_positions = compact_positions(&part_sizes, gap_mm);
        for (part, &primary_pos) in row.parts.iter().zip(part_positions.iter()) {
            let (x_mm, y_mm) = match axis {
                VacuumDirection::Width => (primary_pos, cross_pos),
                VacuumDirection::Height => (cross_pos, primary_pos),
                VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
            };
            placements.push(Placement {
                item_id: part.part.item_id.clone(),
                instance: part.part.instance,
                x_mm,
                y_mm,
                width_mm: part.width_mm,
                height_mm: part.height_mm,
                rotated: part.rotated,
                pattern_direction: part.part.pattern_direction,
            });
        }
    }

    placements
}

fn compact_positions(sizes: &[f64], min_gap: f64) -> Vec<f64> {
    match sizes {
        [] => Vec::new(),
        [_] => vec![0.0],
        _ => {
            let mut positions = Vec::with_capacity(sizes.len());
            let mut cursor = 0.0;
            for size in sizes {
                positions.push(cursor);
                cursor += *size + min_gap;
            }
            positions
        }
    }
}

fn used_bbox_for_rows(
    rows: &[VacuumRow],
    axis: VacuumDirection,
    usable_width: f64,
    usable_height: f64,
    gap_mm: f64,
) -> VacuumUsedBbox {
    let placements = rows_to_placements(rows, axis, usable_width, usable_height, gap_mm);
    used_bbox_for_placements(&placements)
}

fn vacuum_telemetry(
    solutions: &[Solution],
    unplaced_items: &[UnplacedItem],
    chosen_direction: VacuumDirection,
    strategy: &'static str,
    usable_width: f64,
    usable_height: f64,
) -> VacuumTelemetry {
    let placed_count = solutions
        .iter()
        .map(|solution| solution.placements.len() as u32)
        .sum::<u32>();
    let placed_area = solutions
        .iter()
        .flat_map(|solution| &solution.placements)
        .map(|placement| placement.width_mm * placement.height_mm)
        .sum::<f64>();
    let sheet_area = usable_width * usable_height * solutions.len() as f64;
    let coverage_ratio = if sheet_area > 0.0 {
        placed_area / sheet_area
    } else {
        0.0
    };
    let used_bbox = solutions
        .first()
        .map(|solution| used_bbox_for_placements(&solution.placements))
        .unwrap_or(VacuumUsedBbox {
            x_mm: 0.0,
            y_mm: 0.0,
            width_mm: 0.0,
            height_mm: 0.0,
        });

    VacuumTelemetry {
        chosen_direction,
        strategy: strategy.to_string(),
        placed_count,
        unplaced_count: unplaced_items.len() as u32,
        coverage_ratio,
        min_clearance_mm: min_clearance(solutions),
        used_bbox,
    }
}

fn used_bbox_for_placements(placements: &[Placement]) -> VacuumUsedBbox {
    if placements.is_empty() {
        return VacuumUsedBbox {
            x_mm: 0.0,
            y_mm: 0.0,
            width_mm: 0.0,
            height_mm: 0.0,
        };
    }
    let min_x = placements
        .iter()
        .map(|placement| placement.x_mm)
        .fold(f64::INFINITY, f64::min);
    let min_y = placements
        .iter()
        .map(|placement| placement.y_mm)
        .fold(f64::INFINITY, f64::min);
    let max_x = placements
        .iter()
        .map(|placement| placement.x_mm + placement.width_mm)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = placements
        .iter()
        .map(|placement| placement.y_mm + placement.height_mm)
        .fold(f64::NEG_INFINITY, f64::max);
    VacuumUsedBbox {
        x_mm: min_x,
        y_mm: min_y,
        width_mm: max_x - min_x,
        height_mm: max_y - min_y,
    }
}

fn min_clearance(solutions: &[Solution]) -> f64 {
    let mut best = f64::INFINITY;
    for solution in solutions {
        let placements = &solution.placements;
        for i in 0..placements.len() {
            for j in (i + 1)..placements.len() {
                best = best.min(rect_clearance(&placements[i], &placements[j]));
            }
        }
    }
    if best.is_finite() {
        best
    } else {
        0.0
    }
}

fn rect_clearance(a: &Placement, b: &Placement) -> f64 {
    let a_right = a.x_mm + a.width_mm;
    let a_bottom = a.y_mm + a.height_mm;
    let b_right = b.x_mm + b.width_mm;
    let b_bottom = b.y_mm + b.height_mm;

    let dx = if a_right <= b.x_mm {
        b.x_mm - a_right
    } else if b_right <= a.x_mm {
        a.x_mm - b_right
    } else {
        0.0
    };
    let dy = if a_bottom <= b.y_mm {
        b.y_mm - a_bottom
    } else if b_bottom <= a.y_mm {
        a.y_mm - b_bottom
    } else {
        0.0
    };

    if dx == 0.0 {
        dy
    } else if dy == 0.0 {
        dx
    } else {
        (dx * dx + dy * dy).sqrt()
    }
}

fn rows_cross_used(rows: &[VacuumRow], gap_mm: f64) -> f64 {
    if rows.is_empty() {
        return 0.0;
    }
    rows.iter().map(|row| row.cross_size_mm).sum::<f64>() + gap_mm * (rows.len() - 1) as f64
}

fn axis_spans(axis: VacuumDirection, usable_width: f64, usable_height: f64) -> (f64, f64) {
    match axis {
        VacuumDirection::Width => (usable_width, usable_height),
        VacuumDirection::Height => (usable_height, usable_width),
        VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
    }
}

fn oriented_size(part: &VacuumPart, rotated: bool) -> (f64, f64) {
    if rotated {
        (part.height_mm, part.width_mm)
    } else {
        (part.width_mm, part.height_mm)
    }
}

fn primary_size(axis: VacuumDirection, width_mm: f64, height_mm: f64) -> f64 {
    match axis {
        VacuumDirection::Width => width_mm,
        VacuumDirection::Height => height_mm,
        VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
    }
}

fn cross_size(axis: VacuumDirection, width_mm: f64, height_mm: f64) -> f64 {
    match axis {
        VacuumDirection::Width => height_mm,
        VacuumDirection::Height => width_mm,
        VacuumDirection::Optimal => unreachable!("optimal is not a concrete axis"),
    }
}

fn max_count_in_span(span: f64, size: f64, gap_mm: f64) -> usize {
    if size <= 0.0 || span + EPS < size {
        return 0;
    }
    (((span + gap_mm + EPS) / (size + gap_mm)).floor() as usize).max(1)
}

fn nearly_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn vacuum_search_budgets_have_hard_caps() {
        let mut advanced = VacuumSearchBudget::for_parts(5_000);
        assert_eq!(advanced.remaining, MAX_WIDTH_FIRST_PROBES);
        for _ in 0..MAX_WIDTH_FIRST_PROBES {
            assert!(advanced.probe());
        }
        assert!(!advanced.probe());
        assert!(advanced.exhausted);

        let baseline = VacuumSearchBudget::legacy();
        assert_eq!(baseline.remaining, MAX_LEGACY_FIT_CHECKS);
        assert!(!baseline.exhausted);
        assert_eq!(MAX_HOMOGENEOUS_COMBINATIONS, 25_000_000);
    }

    #[test]
    fn nested_width_first_has_a_hard_part_count_boundary() {
        assert!(nested_width_first_enabled(256));
        assert!(!nested_width_first_enabled(257));
        assert!(min_film_search_enabled(256));
        assert!(!min_film_search_enabled(257));
    }

    #[test]
    fn min_film_compares_the_complete_standard_pick_after_quota_recovery() {
        // The row and original nested planners leave a copy pending here.
        // Standard can recover it on the third load. The film planner
        // must compare against that complete, shorter arrangement.
        let sizes = [
            (340, 720),
            (890, 570),
            (520, 965),
            (460, 890),
            (950, 980),
            (1050, 900),
            (720, 495),
            (920, 430),
            (1100, 195),
            (920, 870),
            (860, 675),
            (810, 450),
        ];
        let items = sizes
            .into_iter()
            .enumerate()
            .map(|(i, (w, h))| {
                serde_json::json!({
                    "id":format!("part{i}"), "width_mm": w as f64 + 0.125,
                    "height_mm": h as f64 + 0.25, "qty": 1 + i % 3,
                    "rotation":"forbid","pattern_direction":"none"
                })
            })
            .collect::<Vec<_>>();
        let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
            "units":"mm","params":{"layout_mode":"vacuum_table","objective":"min_sheets",
                "kerf_mm":4.125, "spacing_mm":1.25, "vacuum":{"direction":"optimal"},
                "trim_mm":{"left":5,"right":8,"top":7.25,"bottom":5.25}},
            "stock":[{"id":"table","width_mm":2000,"height_mm":2400,"qty":3}],
            "items":items
        }))
        .unwrap();
        let meter = FilmMeter::new(2000.0, 2400.0, req.params.trim_mm);
        let evaluate = |req: &OptimizeRequest| {
            let plan = run_vacuum_layout(req).unwrap();
            assert!(plan.unplaced_items.is_empty());
            let loads = plan
                .solutions
                .into_iter()
                .map(|s| s.placements)
                .collect::<Vec<_>>();
            let score = film_score(&loads, &meter);
            assert_eq!(score.0, 24);
            assert_eq!(score.1, 3);
            score
        };
        let standard = evaluate(&req);
        req.params.vacuum.as_mut().unwrap().algorithm = Some(VacuumAlgorithm::MinFilm);
        let film = evaluate(&req);
        assert!(!film_score_is_better(standard, film));
    }

    #[test]
    fn min_film_packing_stops_at_the_probe_budget() {
        let parts = (0..40)
            .map(|seq| VacuumPart {
                seq,
                item_id: format!("p{seq}"),
                instance: 1,
                width_mm: 100.0,
                height_mm: 100.0,
                can_rotate: false,
                pattern_direction: PatternDirection::None,
            })
            .collect::<Vec<_>>();
        let order = (0..parts.len()).collect::<Vec<_>>();
        let film = FilmMeter::new(
            1050.0,
            2800.0,
            Trim {
                left: 0.0,
                right: 0.0,
                top: 0.0,
                bottom: 0.0,
            },
        );
        let wide = FilmTable {
            along: 2800.0,
            across: 1050.0,
            gap_mm: 10.0,
        };
        let narrow = FilmTable {
            along: 100.0,
            across: 100.0,
            gap_mm: 10.0,
        };
        let mut work = FilmWorkspace {
            probes: MIN_FILM_PROBES - 5,
            ..Default::default()
        };
        let packed = pack_film_order(&parts, &order, &film, wide, 40, &mut work);
        assert!(packed.is_none());
        assert!(work.probes <= MIN_FILM_PROBES + 1);
        work.probes = 0;
        let score = pack_film_order(&parts, &order, &film, wide, 40, &mut work)
            .expect("a fresh budget packs 40 parts");
        assert!(work.unplaced.is_empty());
        assert_eq!((score.0, score.1), (40, 1));
        assert!(work.probes < MIN_FILM_PROBES);
        // A later order may reuse a page containing stale placements.
        // On a two-part order only those two must contribute to the bill.
        let small = pack_film_order(&parts, &order[..2], &film, wide, 40, &mut work).unwrap();
        assert_eq!(small, (2, 1, 0, 100.0));

        work.complete_in = Some(1);
        assert!(pack_film_order(&parts, &order[..2], &film, narrow, 40, &mut work).is_none());
        assert!(work.probes < MIN_FILM_PROBES);
        work.complete_in = None;
        let limited = pack_film_order(&parts, &order[..2], &film, narrow, 1, &mut work).unwrap();
        assert_eq!(limited.0, 1);
        assert_eq!(work.unplaced, [1]);
    }

    #[test]
    fn film_meter_counts_marks_from_the_stock_edge() {
        let trimmed = FilmMeter::new(1050.0, 2800.0, Trim { left: 5.0, right: 0.0, top: 20.0, bottom: 0.0 });
        assert_eq!(trimmed.marks_passed(780.0), 0);
        assert_eq!(trimmed.marks_passed(790.0), 1);
        assert_eq!(trimmed.marks_passed(1790.0), 2);
        let plain = FilmMeter::new(1050.0, 2800.0, Trim { left: 0.0, right: 0.0, top: 0.0, bottom: 0.0 });
        assert_eq!(plain.marks_passed(800.0000005), 0);
        assert_eq!(plain.marks_passed(800.00001), 1);
        assert_eq!(plain.marks_passed(1800.0000005), 1);
        let landscape = FilmMeter::new(2800.0, 1050.0, Trim { left: 20.0, right: 0.0, top: 0.0, bottom: 0.0 });
        assert!(!landscape.long_is_y);
        assert_eq!(landscape.marks_passed(790.0), 1);
    }
}
