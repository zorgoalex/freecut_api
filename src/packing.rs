//! Bounded final constructions for a single stock size. Start with the
//! incumbent's actual placements and sheet IDs. A stock-limited job can
//! additionally recover pending pieces, never exchange or omit placed ones.
//! Oversized pieces remain excluded. For identical sheet dimensions and
//! fixed inventory, saving a sheet also strictly reduces waste.

mod batches;
mod bounds;
mod geometry;
mod offcuts;
pub(crate) mod regions;
mod reinsert;
mod relax;
mod repeated;
mod rounded;
mod salvage;
mod search;
mod skyline;
mod slicing;
mod strips;
#[cfg(test)]
mod tests;
mod transfer;

use crate::models::{
    CutQuality, Engine, Item, LayoutMode, OptimizeRequest, PatternDirection, Placement, Rotation,
    Solution, UnplacedItem, VacuumAlgorithm, VacuumDirection,
};
use crate::vacuum::FilmMeter;
use bounds::sheet_bound;
pub(crate) use geometry::{separated, sliceable, stock_sliceable, valid_load, valid_sheet};
use std::cell::OnceCell;
use std::cmp::Reverse;

const MAX_PARTS: usize = 512;
const SCALE: f64 = 1000.0;
const EPS: f64 = 1.0e-7;

fn units(v: f64) -> Option<u32> {
    let n = (v * SCALE).round();
    // Reject sub-grid inputs instead of changing the requested clearance
    // or rounding a film end across a mark. At most 512 padded sheets of
    // 100 m x 100 m fit comfortably in a u64 area accumulator.
    ((0.0..=100_000_000.0).contains(&n) && (n / SCALE - v).abs() < 1.0e-9).then_some(n as u32)
}

// The ordinary sheet engine has already rounded each item to 0.001
// mm in prepare_input. Match that conversion and check it against every
// returned placement. Vacuum geometry keeps the original floating sizes.
fn part_units(v: f64, vacuum: bool) -> Option<u32> {
    if vacuum {
        units(v)
    } else {
        units((v * SCALE).round() / SCALE)
    }
}

fn area(w: u32, h: u32) -> u64 {
    u64::from(w) * u64::from(h)
}

#[derive(Clone, Copy)]
struct Rect {
    x: u32,
    y: u32,
    right: u32,
    bottom: u32,
}

impl Rect {
    fn width(self) -> u32 {
        self.right - self.x
    }
    fn height(self) -> u32 {
        self.bottom - self.y
    }
    fn area(self) -> u64 {
        area(self.width(), self.height())
    }
    fn contains(self, r: Self) -> bool {
        self.x <= r.x && self.y <= r.y && self.right >= r.right && self.bottom >= r.bottom
    }
    fn intersects(self, r: Self) -> bool {
        self.x < r.right && self.y < r.bottom && r.x < self.right && r.y < self.bottom
    }
}

// Add one gap to the right/bottom of each piece and of the sheet. Two
// adjacent pieces then share one clearance. No extra trim at the far edge.
#[derive(Clone, Copy)]
struct Board {
    w: u32,
    h: u32,
    gap: u32,
}

impl Board {
    // Sweep right edges, maintaining the highest obstruction in the
    // current band. Compute both the physical corner and what remains
    // after reserving a cutting gap for a future job.
    fn corner(self, rectangles: &mut [Rect]) -> (u64, u64) {
        let (w, h) = (self.w - self.gap, self.h - self.gap);
        rectangles.sort_unstable_by_key(|r| Reverse(r.right));
        let (mut edge, mut corner, mut clear) = (0, 0, 0);
        for r in rectangles.iter() {
            corner = corner.max(area(self.w - r.right, h - edge));
            let depth = if edge == 0 {
                h
            } else {
                h.saturating_sub(edge + self.gap)
            };
            clear = clear.max(area(w.saturating_sub(r.right), depth));
            edge = edge.max(r.bottom - self.gap);
        }
        (
            corner.max(area(w, h - edge)),
            clear.max(area(w, h.saturating_sub(edge + self.gap))),
        )
    }
}

#[derive(Clone, Copy)]
struct Part {
    w: u32,
    h: u32,
    rotate: bool,
}

#[derive(Clone, Copy)]
struct Placed {
    id: usize,
    rect: Rect,
    rotated: bool,
}

#[derive(Clone, Default)]
struct Layout {
    placed: Vec<Placed>,
    ends: Vec<usize>,
}

impl Layout {
    fn sheets(&self) -> impl Iterator<Item = &[Placed]> {
        self.ends.iter().scan(0, |start, &end| {
            let sheet = &self.placed[*start..end];
            *start = end;
            Some(sheet)
        })
    }
}

#[derive(Clone, Copy)]
enum Goal {
    Sheet { slicing: bool, protect_lead: bool },
    Feed { explicit: bool },
    Film { meter: FilmMeter, along_x: bool },
}

struct Problem<'a> {
    board: Board,
    goal: Goal,
    transpose: bool,
    parts: Vec<Part>,
    source: Vec<(&'a Item, u32)>,
}

impl<'a> Problem<'a> {
    fn read(
        req: &'a OptimizeRequest,
        incumbent: &[Solution],
        axis: Option<VacuumDirection>,
        backlog: &[UnplacedItem],
    ) -> Option<(Self, Layout)> {
        Self::read_up_to(req, incumbent, axis, backlog, MAX_PARTS)
    }

    // The full solver uses at most MAX_PARTS. A larger inventory is
    // only accepted for constructing a cut tree without scoring totals.
    fn read_up_to(
        req: &'a OptimizeRequest,
        incumbent: &[Solution],
        axis: Option<VacuumDirection>,
        backlog: &[UnplacedItem],
        limit: usize,
    ) -> Option<(Self, Layout)> {
        Self::read_indexed(req, incumbent, axis, backlog, limit, &req.instance_rows())
    }

    fn read_indexed(
        req: &'a OptimizeRequest,
        incumbent: &[Solution],
        axis: Option<VacuumDirection>,
        backlog: &[UnplacedItem],
        limit: usize,
        instance_row: &impl Fn(&str, u32) -> Option<usize>,
    ) -> Option<(Self, Layout)> {
        let n = incumbent.iter().map(|s| s.placements.len()).sum::<usize>()
            + backlog.iter().filter(|p| p.reason == "qty_limit").count();
        if !(1..=limit).contains(&n) || (axis.is_some() && n > 256) {
            return None;
        }
        let stock = incumbent.first()?;
        if req
            .stock
            .iter()
            .any(|s| s.width_mm != stock.width_mm || s.height_mm != stock.height_mm)
        {
            return None;
        }
        let p = &req.params;
        let trim = p.trim_mm;
        for dimension in [
            stock.width_mm,
            stock.height_mm,
            p.kerf_mm,
            p.spacing_mm,
            trim.left,
            trim.right,
            trim.top,
            trim.bottom,
        ] {
            units(dimension)?;
        }
        let gap = units(p.kerf_mm + p.spacing_mm)?;
        let mut w = units(stock.width_mm - trim.left - trim.right)? + gap;
        let mut h = units(stock.height_mm - trim.top - trim.bottom)? + gap;
        if w.max(h) > 100_000_000 {
            return None;
        }
        let goal = match axis {
            Some(_) => {
                let v = p.vacuum.as_ref();
                if v.and_then(|v| v.algorithm) == Some(VacuumAlgorithm::MinFilm) {
                    Goal::Film {
                        meter: FilmMeter::new(stock.width_mm, stock.height_mm, trim),
                        along_x: (stock.width_mm > stock.height_mm)
                            != (axis == Some(VacuumDirection::Height)),
                    }
                } else {
                    let dir = v
                        .and_then(|v| v.direction)
                        .unwrap_or(VacuumDirection::Optimal);
                    Goal::Feed {
                        explicit: dir != VacuumDirection::Optimal,
                    }
                }
            }
            None => Goal::Sheet {
                protect_lead: p
                    .profile_pool
                    .as_ref()
                    .is_some_and(|p| p.enabled.unwrap_or(true)),
                slicing: p.layout_mode.unwrap_or(LayoutMode::Guillotine) == LayoutMode::Guillotine,
            },
        };
        // Feed always points down in search coordinates. For MinFilm the
        // physical film axis may differ from an explicit row direction.
        let transpose = axis == Some(VacuumDirection::Height);
        if transpose {
            std::mem::swap(&mut w, &mut h);
        }
        let mut parts = Vec::with_capacity(n);
        let mut source = Vec::with_capacity(n);
        let mut old = Layout::default();
        let mut ordered = Vec::with_capacity(n);
        for sheet in incumbent {
            if sheet.placements.is_empty()
                || sheet.width_mm != stock.width_mm
                || sheet.height_mm != stock.height_mm
            {
                return None;
            }
            for a in &sheet.placements {
                let j = instance_row(&a.item_id, a.instance)?;
                ordered.push((j, a.instance, ordered.len(), Some(a)));
            }
            old.ends.push(ordered.len());
        }
        for missing in backlog.iter().filter(|p| p.reason == "qty_limit") {
            let j = instance_row(&missing.item_id, missing.instance)?;
            ordered.push((j, missing.instance, ordered.len(), None));
        }
        // Canonical instance order makes the search independent of the order
        // of a GA winner and of HashMap iteration.
        ordered.sort_unstable_by_key(|&(j, k, _, _)| (j, k));
        let mut prev = None;
        let mut placements = Vec::with_capacity(n);
        for (j, k, idx, a) in ordered {
            let i = &req.items[j];
            if prev == Some((j, k)) {
                return None;
            }
            prev = Some((j, k));
            let (mut u, mut v) = (
                part_units(i.width_mm, axis.is_some())?,
                part_units(i.height_mm, axis.is_some())?,
            );
            if u == 0 || v == 0 {
                return None;
            }
            let rotate =
                i.rotation == Rotation::Allow90 && i.pattern_direction == PatternDirection::None;
            if transpose {
                std::mem::swap(&mut u, &mut v);
            }
            let id = parts.len();
            parts.push(Part {
                w: u + gap,
                h: v + gap,
                rotate,
            });
            source.push((i, k));
            let Some(a) = a else {
                continue;
            };
            let (mut x, mut y) = (units(a.x_mm)?, units(a.y_mm)?);
            let (mut aw, mut ah) = (units(a.width_mm)?, units(a.height_mm)?);
            if transpose {
                std::mem::swap(&mut x, &mut y);
                std::mem::swap(&mut aw, &mut ah);
            }
            let (rw, rh) = if a.rotated { (v, u) } else { (u, v) };
            if (a.rotated && !rotate)
                || (aw, ah) != (rw, rh)
                || a.pattern_direction != i.pattern_direction
            {
                return None;
            }
            let rect = Rect {
                x,
                y,
                right: x + rw + gap,
                bottom: y + rh + gap,
            };
            if rect.right > w || rect.bottom > h {
                return None;
            }
            placements.push((
                idx,
                Placed {
                    id,
                    rect,
                    rotated: a.rotated,
                },
            ));
        }
        placements.sort_unstable_by_key(|p| p.0);
        old.placed = placements.into_iter().map(|p| p.1).collect();
        Some((
            Self {
                board: Board { w, h, gap },
                goal,
                transpose,
                parts,
                source,
            },
            old,
        ))
    }

    fn finalize(
        &self,
        choice: Option<Layout>,
        incumbent: &[Solution],
        original: &Layout,
        polish: &mut usize,
    ) -> Option<Vec<Solution>> {
        if choice.is_none() && original.placed.len() != self.parts.len() {
            return None;
        }
        // solve() already checked connectivity for a winning layout.
        // Re-evaluate only after moving parts. A recovered piece changes
        // the inventory and a film plan has separate acceptance rules.
        let replaced = choice.is_some();
        let mut changed = false;
        let mut selected = choice.unwrap_or_else(|| original.clone());
        let saved = if replaced
            && selected.ends.len() == original.ends.len()
            && selected.placed.len() == original.placed.len()
            && !matches!(self.goal, Goal::Film { .. })
        {
            Some(selected.clone())
        } else {
            None
        };
        if matches!(self.goal, Goal::Sheet { .. }) {
            changed |= selected.align_offcuts(self.board);
        }
        changed |= selected.compact_sheet(self);
        if *polish > 0 && slicing::polish(self, &mut selected, polish) {
            selected.compact_sheet(self);
            changed = true;
        }
        if !changed && !replaced {
            return None;
        }
        // Alignment, local compaction and alternative slicing trees can
        // change connectivity even after the global layout passed.
        if changed
            && !self.protect_offcuts(original, &selected, &OnceCell::new())
            && (!self.slicing()
                || incumbent
                    .iter()
                    .all(|s| sliceable(&s.placements, self.board.gap as f64 / SCALE)))
        {
            return self.emit(&saved?, incumbent, original);
        }
        self.emit(&selected, incumbent, original)
    }

    // Visual connectivity uses 10 mm cells with no kerf inflation.
    // Ignore tiny islands under 5,000 mm², track all other material
    // outside each sheet's main component and enclosed pockets separately.
    fn fragmentation(&self, layout: &Layout) -> Fragmentation {
        const CELL: u32 = 10_000;
        let board = self.board;
        let width = ((board.w - board.gap) / CELL) as usize;
        let height = ((board.h - board.gap) / CELL) as usize;
        let mut stats = Fragmentation::default();
        for sheet in layout.sheets() {
            let boxes = sheet.iter().map(|p| {
                let r = p.rect;
                (
                    (r.x / CELL) as usize,
                    (r.y / CELL) as usize,
                    (r.right - board.gap).div_ceil(CELL) as usize,
                    (r.bottom - board.gap).div_ceil(CELL) as usize,
                )
            });
            let c = regions::regions(width, height, boxes, 50);
            if self.slicing() {
                stats.recovered += salvage::recoverable(board, sheet);
            }
            if matches!(self.goal, Goal::Feed { .. }) {
                stats.feed += sheet
                    .iter()
                    .map(|p| u64::from(p.rect.bottom - board.gap))
                    .max()
                    .unwrap_or(0);
            }
            if sheet.len() >= 2 {
                stats.corridors += reinsert::voids(sheet, board.gap, true)
                    + reinsert::voids(sheet, board.gap, false);
            }
            stats.zones += c.count;
            stats.secondary += c.total - c.largest;
            stats.interior += c.interior;
        }
        stats
    }

    fn protect_offcuts(
        &self,
        old: &Layout,
        new: &Layout,
        baseline: &OnceCell<Fragmentation>,
    ) -> bool {
        if old.ends.len() != new.ends.len()
            || old.placed.len() != new.placed.len()
            || matches!(self.goal, Goal::Feed { explicit: true })
        {
            return true;
        }
        // Film marks and occupied length have priority. If both stay
        // constant, fragmentation matters just as on ordinary sheets.
        if let Goal::Film { meter, along_x } = &self.goal {
            let cost = |layout: &Layout| {
                let mut marks = 0;
                let mut length = 0;
                for sheet in layout.sheets() {
                    let r = offcuts::extent(sheet, self.board);
                    let end = (if *along_x { r.right } else { r.bottom }) - self.board.gap;
                    length += u64::from(end);
                    marks += meter.marks_passed(end as f64 / SCALE);
                }
                (marks, length)
            };
            if cost(new) < cost(old) {
                return true;
            }
        }
        self.preserves_regions(old, new, baseline)
    }

    fn preserves_regions(
        &self,
        old: &Layout,
        new: &Layout,
        baseline: &OnceCell<Fragmentation>,
    ) -> bool {
        let a = baseline.get_or_init(|| self.fragmentation(old));
        let b = self.fragmentation(new);
        // Only a shorter automatic feed can pay for an extra corridor.
        // Bound the increase by the full-width strip that was saved.
        // On regular sheets both feed lengths are zero.
        let saved = a.feed.saturating_sub(b.feed) * u64::from(self.board.w - self.board.gap);
        b.recovered >= a.recovered
            && b.zones <= a.zones
            && b.secondary <= a.secondary
            && b.interior <= a.interior
            && b.corridors.saturating_sub(a.corridors) <= saved
    }

    fn emit(
        &self,
        layout: &Layout,
        incumbent: &[Solution],
        original: &Layout,
    ) -> Option<Vec<Solution>> {
        if layout.ends.len() > incumbent.len()
            || layout.ends.last().copied() != Some(layout.placed.len())
            || layout.placed.len() < original.placed.len()
        {
            return None;
        }
        let mut seen = vec![false; self.parts.len()];
        let mut sheets = Vec::with_capacity(layout.ends.len());
        for (base, placed) in incumbent.iter().zip(layout.sheets()) {
            let mut placements = Vec::with_capacity(placed.len());
            for p in placed {
                let part = *self.parts.get(p.id)?;
                let expected = if p.rotated {
                    (part.h, part.w)
                } else {
                    (part.w, part.h)
                };
                if std::mem::replace(&mut seen[p.id], true)
                    || (p.rotated && !part.rotate)
                    || (p.rect.width(), p.rect.height()) != expected
                {
                    return None;
                }
                let (item, instance) = self.source[p.id];
                let (width_mm, height_mm) = if matches!(self.goal, Goal::Sheet { .. }) {
                    // Same units and rotation as in the original response.
                    let dims = (
                        p.rect.width() - self.board.gap,
                        p.rect.height() - self.board.gap,
                    );
                    (dims.0 as f64 / SCALE, dims.1 as f64 / SCALE)
                } else if p.rotated {
                    (item.height_mm, item.width_mm)
                } else {
                    (item.width_mm, item.height_mm)
                };
                let (x, y) = if self.transpose {
                    (p.rect.y, p.rect.x)
                } else {
                    (p.rect.x, p.rect.y)
                };
                placements.push(Placement {
                    item_id: item.id.clone(),
                    instance,
                    x_mm: x as f64 / SCALE,
                    y_mm: y as f64 / SCALE,
                    width_mm,
                    height_mm,
                    rotated: p.rotated,
                    pattern_direction: item.pattern_direction,
                });
            }
            let sheet = Solution {
                stock_id: base.stock_id.clone(),
                index: base.index,
                width_mm: base.width_mm,
                height_mm: base.height_mm,
                trim_mm: base.trim_mm,
                placements,
            };
            if !valid_sheet(&sheet, self.board.gap as f64 / SCALE, self.slicing()) {
                return None;
            }
            sheets.push(sheet);
        }
        // Emitting every original id exactly once is mandatory. The
        // additional ids, if any, can only be drawn from the qty backlog.
        original.placed.iter().all(|p| seen[p.id]).then_some(sheets)
    }

    fn slicing(&self) -> bool {
        matches!(self.goal, Goal::Sheet { slicing: true, .. })
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct Score {
    sheets: usize,
    bbox: u64,
    corner: u64,
    usable_corner: u64,
    largest: u64,
    min_used: u64,
    feed: u64,
    marks: usize,
}

impl Score {
    fn measure(problem: &Problem, layout: &Layout, scratch: &mut Vec<Rect>) -> Self {
        let board = problem.board;
        let gap = board.gap;
        let (w, h) = (board.w - gap, board.h - gap);
        let mut score = Self {
            sheets: layout.ends.len(),
            min_used: u64::MAX,
            ..Self::default()
        };
        for sheet in layout.sheets() {
            debug_assert!(!sheet.is_empty(), "cannot score an empty sheet");
            let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
            let mut used = 0;
            scratch.clear();
            for p in sheet {
                let r = p.rect;
                left = left.min(r.x);
                top = top.min(r.y);
                right = right.max(r.right - gap);
                bottom = bottom.max(r.bottom - gap);
                used += area(r.width() - gap, r.height() - gap);
                scratch.push(r);
            }
            score.min_used = score.min_used.min(used);
            score.bbox += area(right - left, bottom - top);
            match &problem.goal {
                Goal::Film { meter, along_x } => {
                    let end = if *along_x { right } else { bottom };
                    score.feed += end as u64;
                    score.marks += meter.marks_passed(end as f64 / SCALE);
                }
                Goal::Feed { .. } => score.feed += bottom as u64,
                _ => {}
            }
            let (corner, clear) = board.corner(scratch);
            score.corner += corner;
            score.usable_corner += clear;
            score.largest = score.largest.max(corner);
        }
        score
    }

    fn eligible(self, old: Self, goal: &Goal, repair: bool) -> bool {
        if self.sheets != old.sheets {
            return self.sheets < old.sheets;
        }
        match goal {
            Goal::Feed { explicit: true } => return false,
            Goal::Feed { explicit: false } if self.feed > old.feed => return false,
            Goal::Film { .. } => return (self.marks, self.feed) < (old.marks, old.feed),
            Goal::Sheet { protect_lead, .. } if repair => {
                return !protect_lead || self.min_used <= old.min_used
            }
            _ => {}
        }
        // Fills of all but the weakest sheet improve iff min_used falls
        // (total part area, sheet dimensions and sheet count are fixed).
        self.keeps_offcuts(old)
            && (self.bbox < old.bbox
                || self.corner > old.corner
                || self.usable_corner > old.usable_corner
                || self.largest > old.largest
                || self.min_used < old.min_used
                || self.feed < old.feed)
    }

    fn keeps_offcuts(self, old: Self) -> bool {
        self.bbox <= old.bbox
            && self.corner >= old.corner
            && self.usable_corner >= old.usable_corner
            && self.largest >= old.largest
            && self.min_used <= old.min_used
    }

    fn loss(self, old: Self) -> u64 {
        old.corner.saturating_sub(self.corner)
            + self.bbox.saturating_sub(old.bbox)
            + old.largest.saturating_sub(self.largest)
            + self.min_used.saturating_sub(old.min_used)
    }

    fn rank(self, old: Self) -> impl Ord {
        // If a valid cut tree fixes an unsliceable incumbent, prefer a
        // repair that also retains the old offcut and leading-sheet fill.
        let loss = if self.sheets == old.sheets {
            self.loss(old)
        } else {
            0
        };
        (
            self.sheets,
            self.marks,
            self.feed,
            loss,
            Reverse(self.corner),
            self.bbox,
            Reverse(self.usable_corner),
            Reverse(self.largest),
            self.min_used,
        )
    }
}

// With an automatic feed direction, do not increase the length of any
// load in longest-first order. This also protects workflows with different
// billing thresholds, without imposing film scoring on the standard mode.
fn feed_dominates(new: &Layout, old: &Layout) -> bool {
    let ends = |layout: &Layout| {
        let mut v = layout
            .sheets()
            .map(|s| s.iter().map(|p| p.rect.bottom).max().unwrap_or(0))
            .collect::<Vec<_>>();
        v.sort_unstable();
        v
    };
    ends(new).iter().zip(ends(old)).all(|(&x, y)| x <= y)
}

#[derive(Clone, Copy)]
struct Effort {
    quality: CutQuality,
    base: usize,
    extra: usize,
    local_trials: usize,
    explore: bool,
    probes: usize,
}

#[derive(Default)]
struct Fragmentation {
    zones: u32,
    secondary: u64,
    interior: u64,
    corridors: u64,
    recovered: u64,
    feed: u64,
}

fn solve(
    problem: &Problem,
    old: &Layout,
    repair: bool,
    effort: Effort,
    budget: &mut usize,
) -> Option<Layout> {
    let n = problem.parts.len();
    // Try both alignments of a single part. The first six rules include
    // both bottommost and leftmost placement. Its membership is fixed.
    if n == 1 && !problem.parts[0].rotate {
        return None;
    }
    let mut scratch = Vec::with_capacity(n);
    let completing = old.placed.len() < n;
    // Incomplete solutions cannot win against *any* complete packing
    // within the original inventory. Limit is always the real sheet count.
    let mut limit = old.ends.len();
    let initial = if completing {
        Score {
            sheets: limit + 1,
            ..Score::default()
        }
    } else {
        Score::measure(problem, old, &mut scratch)
    };
    let explicit = matches!(problem.goal, Goal::Feed { explicit: true });
    if explicit && initial.sheets == 1 {
        return None;
    }
    let fragmentation = OnceCell::new();
    let improves = |layout: &Layout, score: Score, best: Option<Score>| {
        score.eligible(initial, &problem.goal, repair)
            && best.is_none_or(|b| score.rank(initial) < b.rank(initial))
            && (repair || problem.protect_offcuts(old, layout, &fragmentation))
            && (!matches!(problem.goal, Goal::Feed { explicit: false })
                || score.sheets < initial.sheets
                || feed_dominates(layout, old))
    };
    let lower = sheet_bound(&problem.parts, problem.board, initial.sheets);
    if lower > limit || (explicit && initial.sheets == lower) {
        return None;
    }
    let cannot_reduce = effort.explore
        && !completing
        && initial.sheets > lower
        && bounds::cannot_reduce(&problem.parts, problem.board, initial.sheets - 1);
    // Explicit feed keeps its row pattern unless a load disappears.
    if explicit && cannot_reduce {
        return None;
    }
    // When two sheets are already the padded lower bound, a complete
    // cut tree beats any incumbent using more sheets, including a
    // partial incumbent on two sheets. Its assignment also works for
    // free nesting. Diagonal clearance is still tried after solve().
    if effort.explore && !cannot_reduce && lower == 2 && limit >= 2 && initial.sheets > 2 {
        if let Some(alternate) = slicing::two(&problem.parts, problem.board, false) {
            return Some(alternate);
        }
    }
    if effort.explore && !cannot_reduce && lower < initial.sheets {
        if let Some(full) = skyline::tile(problem, lower, effort.quality) {
            return Some(full);
        }
    }
    let sheet = matches!(problem.goal, Goal::Sheet { .. });
    let dense = if effort.explore && !cannot_reduce && lower == 1 && (sheet || initial.sheets > 1) {
        slicing::DenseSheet::new(
            &problem.parts,
            problem.board,
            problem.slicing(),
            effort.quality != CutQuality::Fast,
            initial.sheets > 1,
        )
    } else {
        None
    };
    // A feed layout can often cut a load with the cheap row orders.
    // Keep block grouping in reserve until those passes fail.
    if sheet {
        if let Some(tree) = dense.as_ref().and_then(|job| job.search(true)) {
            return Some(tree);
        }
    }
    let mut search = search::Search::new(n, *budget);
    let mut trials = search::Trials::default();
    let mut layout = Layout::default();
    let mut winner = Layout::default();
    let mut best = None::<Score>;
    // Spend the reserve only while the winner still lacks a cut tree.
    let max_extra = if repair {
        effort.extra.max(500)
    } else {
        effort.extra
    };
    // Wide jobs spend most of their time scanning free rectangles.
    // Prioritize the diverse fixed prefix and the independent beam.
    let prefix_only = n >= 48 && effort.quality != CutQuality::Max && !(repair || completing);
    for index in 0..effort.base + max_extra {
        if crate::admission::cancelled() {
            return None;
        }
        // For a large one- or two-sheet repair reserve time for
        // alternative groups and contours. Keep the wider order
        // search on other jobs where it can still save a sheet.
        if repair
            && n >= 24
            && limit <= 2
            && best.is_some()
            && index >= effort.base + 64
            && effort.quality != CutQuality::Max
        {
            break;
        }
        if index >= effort.base + effort.extra && best.is_some() {
            break;
        }

        if search.budget == 0
            || (index >= effort.base
                && (prefix_only || (limit <= lower && (!(repair || completing) || best.is_some()))))
        {
            break;
        }
        // An explicit feed direction keeps its original row pattern at
        // equal load count. Do not construct that last load unnecessarily.
        let seek_fewer = explicit && !completing && limit == initial.sheets;
        let allowed = limit - usize::from(seek_fewer);
        // For automatic feed, eligible() requires the same offcut
        // guarantees as for sheet stock. Film scoring can trade a
        // larger envelope for fewer marks, so it must run unpruned.
        search.max_bbox =
            (allowed == initial.sheets && !repair && !matches!(problem.goal, Goal::Film { .. }))
                .then_some(initial.bbox);
        if !search.distinct(problem, index, allowed, &mut layout, &mut trials) {
            continue;
        }
        let mut score = Score::measure(problem, &layout, &mut scratch);
        // A promising layout can be blocked only by an offcut in a
        // different corner. Try reflecting it before rejecting it.
        if matches!(problem.goal, Goal::Sheet { .. })
            && score.sheets == initial.sheets
            && score.bbox <= initial.bbox
            && score.min_used <= initial.min_used
            && score.corner < initial.corner
            && layout.align_offcuts(problem.board)
        {
            score = Score::measure(problem, &layout, &mut scratch);
        }
        if !improves(&layout, score, best) {
            continue;
        }
        best = Some(score);
        limit = score.sheets;
        std::mem::swap(&mut winner, &mut layout);
    }
    *budget = search.budget;
    if (*budget > 0 && limit > lower) || (repair && best.is_none()) {
        // The small exact solver is especially useful when a guillotine
        // repair must fit into the same number of sheets.
        let cap = if repair && best.is_none() {
            2048
        } else if effort.quality == CutQuality::Max {
            512
        } else {
            96
        };
        if let Some(alternate) = slicing::solve(&problem.parts, problem.board, cap, budget) {
            let score = Score::measure(problem, &alternate, &mut scratch);
            if improves(&alternate, score, best) {
                best = Some(score);
                limit = score.sheets;
                winner = alternate;
            }
        }
    }
    let need_full = (repair || completing) && best.is_none();
    if effort.explore && (need_full || !cannot_reduce && limit > lower) {
        let target = if need_full { limit } else { limit - 1 };
        // For long orders, try selecting densely filled sheets before
        // widening the contour search, even on shorter quality tiers.
        let try_patterns = n >= 64 || (effort.quality == CutQuality::Max && n >= 24);
        let short = n > 96
            && effort.quality != CutQuality::Max
            && !need_full
            && matches!(problem.goal, Goal::Sheet { .. });
        let mut accepts = |candidate: &Layout| {
            let score = Score::measure(problem, candidate, &mut scratch);
            improves(candidate, score, best)
        };
        if try_patterns {
            if let Some(alternate) = search::dense_sheets(
                &problem.parts,
                problem.board,
                problem.slicing(),
                target,
                short,
            )
            .filter(&mut accepts)
            {
                return Some(alternate);
            }
        }
        // Once the incumbent has a valid replacement, it is safe to
        // aim for two sheets even when we started with a cut-tree repair.
        if target == 2 && (!repair || !need_full) {
            if let Some(alternate) =
                slicing::blocks(&problem.parts, problem.board, target).filter(&mut accepts)
            {
                return Some(alternate);
            }
        }
        // A speculative attempt to add missing copies can still fall
        // back to the mandatory inventory. Reserve the full cut-tree
        // repair budget for a failure on the mandatory set itself.
        let purpose = if !need_full {
            skyline::Purpose::Reduce
        } else if completing {
            skyline::Purpose::Complete
        } else {
            skyline::Purpose::Repair
        };
        if let Some(alternate) =
            skyline::find(problem, target, effort.quality, purpose).filter(&mut accepts)
        {
            return Some(alternate);
        }
        if !need_full {
            if let Some(alternate) = skyline::cover(problem, target).filter(&mut accepts) {
                return Some(alternate);
            }
        }
        // The narrow tree considers nine roots. After the beam, a
        // different ranking keeps ten smaller blocks available.
        if target == 2 && (effort.quality != CutQuality::Fast || problem.slicing()) {
            if let Some(alternate) =
                slicing::two(&problem.parts, problem.board, true).filter(&mut accepts)
            {
                return Some(alternate);
            }
        }
        if target == 1 && problem.slicing() {
            if let Some(alternate) =
                slicing::blocks(&problem.parts, problem.board, target).filter(&mut accepts)
            {
                return Some(alternate);
            }
        }
        if target == 1 {
            if let Some(job) = dense {
                if !sheet {
                    if let Some(tree) = job.search(true).filter(&mut accepts) {
                        return Some(tree);
                    }
                }
                if let Some(tree) = job.search(false).filter(&mut accepts) {
                    return Some(tree);
                }
            }
        }
        // Re-evaluate the whole inventory only when the cheaper rules
        // and the contour search could not close the target.
        if let Some(alternate) = search::joint::find(problem, target).filter(&mut accepts) {
            return Some(alternate);
        }
        if let Some(alternate) = search::across::find(problem, target).filter(&mut accepts) {
            return Some(alternate);
        }
        // A sparse final sheet can still disappear when two earlier
        // sheets exchange parts. Never leave an unrepaired sheet or a
        // pending copy outside the current full layout.
        if sheet && !need_full {
            let source = if best.is_some() { &winner } else { old };
            if let Some(alternate) = slicing::empty_sheet(problem, source).filter(&mut accepts) {
                return Some(alternate);
            }
        }
        if let Some(alternate) =
            search::alternate_orders(&problem.parts, problem.board, problem.slicing(), target)
                .filter(&mut accepts)
        {
            return Some(alternate);
        }
    }
    best.map(|_| winner)
}

pub(crate) fn improve(
    req: &OptimizeRequest,
    incumbent: &[Solution],
    axis: Option<VacuumDirection>,
) -> Option<Vec<Solution>> {
    if axis.is_none() {
        let first = incumbent.first()?;
        let mixed = req
            .stock
            .iter()
            .any(|s| s.width_mm != first.width_mm || s.height_mm != first.height_mm);
        let large = incumbent.iter().map(|s| s.placements.len()).sum::<usize>() > MAX_PARTS;
        if mixed || large {
            return batches::improve(req, incumbent);
        }
    }
    optimize(req, incumbent, axis, &[])
}

pub(crate) fn finish(
    req: &OptimizeRequest,
    incumbent: &[Solution],
    axis: Option<VacuumDirection>,
    missing: &[UnplacedItem],
) -> Option<Vec<Solution>> {
    if missing.iter().any(|p| p.reason == "qty_limit") {
        if let Some(recovered) = optimize(req, incumbent, axis, missing) {
            return Some(recovered);
        }
    }
    improve(req, incumbent, axis).or_else(|| {
        if axis.is_none()
            && req.params.layout_mode.unwrap_or(LayoutMode::Guillotine) == LayoutMode::Guillotine
        {
            batches::with_spare(req, incumbent)
        } else {
            None
        }
    })
}

/// A recovered piece is identified by its original id and copy number,
/// even if another instance of the same item remains out of stock.
pub(crate) fn remove_recovered(missing: &mut Vec<UnplacedItem>, sheets: &[Solution]) {
    missing.retain(|m| {
        m.reason != "qty_limit"
            || !sheets
                .iter()
                .flat_map(|s| &s.placements)
                .any(|p| p.item_id == m.item_id && p.instance == m.instance)
    });
}

fn optimize(
    req: &OptimizeRequest,
    incumbent: &[Solution],
    axis: Option<VacuumDirection>,
    backlog: &[UnplacedItem],
) -> Option<Vec<Solution>> {
    if crate::admission::cancelled() {
        return None;
    }
    let (problem, old) = Problem::read(req, incumbent, axis, backlog)?;
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    let repair = problem.slicing() && incumbent.iter().any(|s| !sliceable(&s.placements, gap));
    let quality = match problem.goal {
        Goal::Film { .. } => CutQuality::Max,
        Goal::Feed { .. } => CutQuality::Fast,
        // An unsuccessful dense-first partition has no frozen groups.
        // Use the full search to recover the target without accepting
        // a partition that cannot actually be cut.
        _ if old.ends.len() > 1
            && req
                .params
                .partition
                .as_ref()
                .is_some_and(|p| p.enabled.unwrap_or(true)) =>
        {
            CutQuality::Max
        }
        _ if req.params.engine == Some(Engine::Heuristic) => {
            req.params.cut_quality.unwrap_or(CutQuality::Fast)
        }
        _ => CutQuality::Max,
    };
    let quick_nested =
        matches!(problem.goal, Goal::Sheet { slicing: false, .. }) && backlog.is_empty();
    let mut effort = match quality {
        CutQuality::Fast => Effort {
            quality,
            base: if quick_nested { 12 } else { 16 },
            extra: 16,
            local_trials: if quick_nested { 4 } else { 6 },
            explore: true,
            probes: 90_000,
        },
        CutQuality::Balanced => Effort {
            quality,
            base: 24,
            // Retain more time for the beam on large nested requests.
            extra: if problem.parts.len() >= 25 { 18 } else { 52 },
            local_trials: 12,
            explore: true,
            probes: 230_000,
        },
        CutQuality::Max => Effort {
            quality,
            base: 64,
            extra: 640,
            local_trials: 32,
            explore: true,
            probes: 1_300_000,
        },
    };
    if problem.slicing() || matches!(problem.goal, Goal::Feed { .. }) {
        if quality == CutQuality::Fast {
            effort.extra = 52;
        }
        if quality == CutQuality::Balanced {
            effort.extra = 112;
        }
    }
    if matches!(problem.goal, Goal::Feed { explicit: true }) {
        // Only a load saving can replace an explicit plan for the
        // same parts. Reordering its intact rows is a separate step.
        effort.extra = 16;
        effort.probes = 45_000;
    }
    if repair {
        // Longer orders consume more of the probe budget per trial.
        effort.extra = effort
            .extra
            .max(if problem.parts.len() < 16 { 320 } else { 144 });
        effort.probes = effort.probes.max(720_000);
    }
    if problem.parts.len() == 1 {
        effort.base = 6;
    }
    let mut budget = effort.probes;
    let mut winner = solve(&problem, &old, repair, effort, &mut budget).or_else(|| {
        if backlog.is_empty() || crate::admission::cancelled() {
            return None;
        }
        search::recover_some(&problem, &old, effort)
    });
    if crate::admission::cancelled() {
        return None;
    }
    // A fast constructive success can return before the transfer
    // phase. If it saved a sheet and still has room to improve, try
    // the same bounded exchange on the new assignment once.
    if let Some(current) = &winner {
        let count = current.ends.len();
        if matches!(problem.goal, Goal::Sheet { .. })
            && count < old.ends.len()
            && (5..=48).contains(&count)
            && (20..=192).contains(&problem.parts.len())
            && problem.parts.len() <= 5 * count
            && sheet_bound(&problem.parts, problem.board, count) < count
        {
            if let Some(smaller) = slicing::empty_sheet(&problem, current) {
                winner = Some(smaller);
            }
        }
    }
    if !repair || winner.is_some() {
        let current = winner.as_ref().unwrap_or(&old);
        if let Some(plan) = slicing::exchange::improve(&problem, current, quality) {
            winner = Some(plan);
        }
    }
    if let Some(smaller) = rounded::improve(&problem, winner.as_ref().unwrap_or(&old)) {
        winner = Some(smaller);
    }
    if let Some(shorter) = search::target_marks(&problem, winner.as_ref().unwrap_or(&old)) {
        winner = Some(shorter);
    }
    if crate::admission::cancelled() {
        return None;
    }
    // One shared budget for exploring alternate single-sheet frontiers.
    let mut polish = if quality == CutQuality::Max {
        320_000
    } else {
        0
    };
    let result = problem.finalize(winner, incumbent, &old, &mut polish);
    // Per-sheet polish cannot add a missing instance on its own.
    if !backlog.is_empty() && result.is_none() {
        return None;
    }
    if matches!(problem.goal, Goal::Feed { explicit: true }) {
        return result.or_else(|| reinsert::polish(req, incumbent, axis, quality));
    }
    let global_repair =
        repair && result.is_some() && backlog.is_empty() && quality == CutQuality::Max;
    let mut refined = polish_sheets(req, incumbent, axis, result, effort, repair, &mut polish);
    if crate::admission::cancelled() {
        return None;
    }
    let current = refined.as_deref().unwrap_or(incumbent);

    // A cuttable global repair may sacrifice a useful corner or move
    // parts off the fuller sheets. At equal count also try leaving
    // membership frozen, with a separate bounded reserve.
    if global_repair && current.len() == incumbent.len() && incumbent.len() > 1 {
        let measure = |sheets: &[Solution]| {
            Problem::read(req, sheets, axis, &[])
                .map(|(p, l)| Score::measure(&p, &l, &mut Vec::new()))
        };
        let initial = Score::measure(&problem, &old, &mut Vec::new());
        if let Some(score) = measure(current) {
            if score.loss(initial) > 0 {
                if let Some(other) =
                    polish_sheets(req, incumbent, axis, None, effort, true, &mut 260_000)
                {
                    if measure(&other).is_some_and(|s| s.rank(initial) < score.rank(initial)) {
                        refined = Some(other);
                    }
                }
            }
        }
    }
    if quality == CutQuality::Max {
        let source = refined.as_deref().unwrap_or(incumbent);
        if let Some(alternate) = slicing::polish_pairs(req, source, axis) {
            refined = Some(alternate);
        }
    }
    let source = refined.as_deref().unwrap_or(incumbent);
    reinsert::polish(req, source, axis, quality).or(refined)
}

fn polish_sheets(
    req: &OptimizeRequest,
    incumbent: &[Solution],
    axis: Option<VacuumDirection>,
    mut result: Option<Vec<Solution>>,
    effort: Effort,
    repair: bool,
    polish: &mut usize,
) -> Option<Vec<Solution>> {
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    let slicing = axis.is_none()
        && req.params.layout_mode.unwrap_or(LayoutMode::Guillotine) == LayoutMode::Guillotine;
    let source = result.as_deref().unwrap_or(incumbent);
    if source.len() < 2 {
        return result;
    }

    // The global winner may have just one badly filled offcut. Improve
    // individual sheets without disturbing membership of the others.
    let mut local_budget = effort.probes / 3;
    // If the same-count lead guard ruled out a global repair, keep
    // membership frozen and retry a bounded number of broken sheets.
    let mut repairs_left = 4;
    let mut fixed = None;
    // Every sheet refers to the same input rows, including oversized
    // copies that occupied earlier public instance numbers.
    let instance_row = req.instance_rows();
    for (i, sheet) in source.iter().enumerate() {
        if crate::admission::cancelled() {
            return None;
        }
        let only = std::slice::from_ref(sheet);
        if sheet.placements.is_empty() || local_budget == 0 {
            continue;
        }
        let Some((sub, prior)) =
            Problem::read_indexed(req, only, axis, &[], MAX_PARTS, &instance_row)
        else {
            continue;
        };
        let broken = repair && result.is_none() && !sliceable(&sheet.placements, gap);
        let retry = broken && repairs_left > 0;
        if retry {
            repairs_left -= 1;
        }
        let local = Effort {
            base: if sheet.placements.len() == 1 {
                6
            } else {
                effort.local_trials
            },
            explore: retry,
            extra: if broken { 128 } else { 0 },
            ..effort
        };
        let winner = solve(&sub, &prior, broken, local, &mut local_budget);
        let Some(mut improved) = sub.finalize(winner, only, &prior, polish) else {
            continue;
        };
        fixed.get_or_insert_with(|| source.to_vec())[i] = improved.remove(0);
    }
    if let Some(sheets) = fixed {
        if sheets.iter().all(|s| valid_sheet(s, gap, slicing)) {
            result = Some(sheets);
        }
    }
    result
}

pub(crate) fn safe_shift(req: &OptimizeRequest, before: &[Solution], after: &[Solution]) -> bool {
    let Some((problem, old)) = Problem::read(req, before, None, &[]) else {
        return false;
    };
    let Some((_, new)) = Problem::read(req, after, None, &[]) else {
        return false;
    };
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    let mut scratch = Vec::new();
    after.iter().all(|s| valid_sheet(s, gap, problem.slicing()))
        && problem.protect_offcuts(&old, &new, &OnceCell::new())
        && Score::measure(&problem, &new, &mut scratch).eligible(
            Score::measure(&problem, &old, &mut scratch),
            &problem.goal,
            false,
        )
}
