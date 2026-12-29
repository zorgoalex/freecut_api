//! Small mixed-format orders. A construction chooses the grouping,
//! then a separate minimum-area matching assigns the actual stock.
//! Keep the incumbents from GA, retries and single-format polishing.
use super::*;

const TYPES: usize = 8;
const PARTS: usize = 96;

// Insert another copy of a stock type, possibly moving its neighbours
// to compatible layouts. Each successful path preserves the number of
// copies already assigned for *every* type. The path visits each type
// at most once, even when many copies of it are in use.
fn augment(t: usize, masks: &[u16], owners: &mut [Option<usize>], seen: &mut u16) -> bool {
    if *seen & (1 << t) != 0 {
        return false;
    }
    *seen |= 1 << t;
    for (i, &mask) in masks.iter().enumerate() {
        if mask & (1 << t) == 0 {
            continue;
        }
        if let Some(old) = owners[i] {
            if !augment(old, masks, owners, seen) {
                continue;
            }
        }
        owners[i] = Some(t);
        return true;
    }
    false
}

// Process the cheapest sheets first. After each prefix of the sorted
// stock we have matched as many copies in that prefix as possible.
// Later insertions preserve all those counts, so the final matching
// uses the least area for this fixed set of layouts.
fn assign(masks: &[u16], order: &[(usize, usize)]) -> Option<Vec<usize>> {
    let mut owners = vec![None; masks.len()];
    let mut remaining = masks.len();
    for &(t, cap) in order {
        for _ in 0..cap.min(remaining) {
            if !augment(t, masks, &mut owners, &mut 0) {
                break;
            }
            remaining -= 1;
        }
        if remaining == 0 {
            break;
        }
    }
    owners.into_iter().collect()
}

fn allocate(
    req: &OptimizeRequest,
    order: &[(usize, usize)],
    layouts: &mut [Solution],
) -> Option<()> {
    let trim = req.params.trim_mm;
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    let mut masks = Vec::with_capacity(layouts.len());
    for sheet in layouts.iter() {
        let (mut width, mut height) = (0.0f64, 0.0f64);
        for p in &sheet.placements {
            // Preserve the single-part eligibility margin and the actual
            // layout extent. A group can still touch the far sheet edge.
            width = width.max(p.x_mm.max(gap) + p.width_mm);
            height = height.max(p.y_mm.max(gap) + p.height_mm);
        }
        let mut mask = 0;
        for (t, stock) in req.stock.iter().enumerate() {
            if width <= stock.width_mm - trim.left - trim.right + 1e-7
                && height <= stock.height_mm - trim.top - trim.bottom + 1e-7
            {
                mask |= 1 << t;
            }
        }
        if mask == 0 {
            return None;
        }
        masks.push(mask);
    }
    let assignment = assign(&masks, order)?;
    let mut counts = [0; TYPES];
    for (sheet, t) in layouts.iter_mut().zip(assignment) {
        let stock = &req.stock[t];
        sheet.stock_id.clone_from(&stock.id);
        sheet.width_mm = stock.width_mm;
        sheet.height_mm = stock.height_mm;
        sheet.index = counts[t];
        counts[t] += 1;
    }
    Some(())
}

pub(super) fn eligible(req: &OptimizeRequest, incumbent: &[Solution]) -> bool {
    req.stock.len() <= TYPES
        && req
            .stock
            .windows(2)
            .any(|s| s[0].width_mm != s[1].width_mm || s[0].height_mm != s[1].height_mm)
        && !req
            .params
            .profile_pool
            .as_ref()
            .is_some_and(|p| p.enabled.unwrap_or(true))
        && incumbent.iter().map(|s| s.placements.len()).sum::<usize>() <= PARTS
}

pub(super) fn improve(req: &OptimizeRequest, incumbent: &[Solution]) -> Option<Vec<Solution>> {
    if !eligible(req, incumbent) {
        return None;
    }
    let active = incumbent.iter().map(|s| s.placements.len()).sum::<usize>();
    let input = prepare_input(req).ok()?;
    let n = input.cut_pieces.len();
    if !(1..=PARTS).contains(&n) {
        return None;
    }
    let mut order: Vec<_> = req
        .stock
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.qty.filter(|&q| q != 0).map_or(n, |q| q as usize)))
        .collect();
    order.sort_by_key(|&(t, _)| {
        let s = input.stock_pieces[t];
        area(s.width, s.length)
    });
    let slicing =
        req.params.layout_mode.unwrap_or(LayoutMode::Guillotine) == LayoutMode::Guillotine;
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    let mut count = incumbent.len() as u32;
    let total = input
        .cut_pieces
        .iter()
        .try_fold(0u128, |a, p| a.checked_add(area(p.width, p.length)))?;
    let mut waste = waste_units(incumbent)?;
    let cheapest = input.stock_pieces[order.first()?.0];
    let minimum = area(cheapest.width, cheapest.length);
    if active == n && count == 1 && waste.checked_add(total)? == minimum {
        return None;
    }
    // A complete proposal can consume up to the old waste plus the
    // area of *all* requested parts. For a recovery the original sheet
    // count is also a hard limit, even if min_waste favours more sheets.
    let max_sheets = |count: u32, waste: u128| {
        let cap = if active < n { incumbent.len() } else { n };
        match req.params.objective {
            Objective::MinSheets => count as usize,
            Objective::MinWaste => {
                (waste.saturating_add(total) / minimum).min(cap as u128) as usize
            }
        }
    };
    let mut placed = active;
    let mut max_count = max_sheets(count, waste);
    let mut best = None;
    let mut consider = |mut sheets: Vec<Solution>, parts: usize, limit: &mut usize| {
        let m = sheets.len() as u32;
        if sheets.len() > *limit || allocate(req, &order, &mut sheets).is_none() {
            return;
        }
        let Some(cost) = waste_units(&sheets) else {
            return;
        };
        // A recovery at the same cost is also useful. Never drop any
        // placed item to make a smaller sheet appear more economical.
        if (is_better_stats(m, cost, count, waste, &req.params.objective)
            || (parts > placed && m == count && cost == waste))
            && sheets
                .iter()
                .all(|s| crate::packing::valid_sheet(s, gap, slicing))
        {
            count = m;
            waste = cost;
            placed = parts;
            best = Some(sheets);
        }
        *limit = max_sheets(count, waste);
    };
    consider(incumbent.to_vec(), active, &mut max_count);
    // One deterministic single-format proposal per distinct size.
    // Even a limited format can yield useful groups for other stock.
    for (t, &s) in input.stock_pieces.iter().enumerate() {
        if crate::admission::cancelled() {
            return None;
        }
        if input.stock_pieces[..t]
            .iter()
            .any(|b| (s.width, s.length) == (b.width, b.length))
        {
            continue;
        }
        // A type that cannot hold one of the parts cannot produce
        // a complete single-format construction. It can still receive
        // a compatible pattern in the matching above.
        let bound = total.div_ceil(area(s.width, s.length));
        if bound > max_count as u128
            || input.cut_pieces.iter().any(|p| {
                (p.width > s.width || p.length > s.length)
                    && (!p.can_rotate || p.length > s.width || p.width > s.length)
            })
        {
            continue;
        }
        let mut opt = Optimizer::new();
        if let Some(stop) = crate::admission::signal() {
            opt.set_ga_cancellation(stop);
        }
        opt.set_cut_width(input.cut_width)
            .set_random_seed(req.params.seed.unwrap_or(0))
            .add_stock_piece(s)
            .add_cut_pieces(input.cut_pieces.iter().cloned());
        let Some(plan) = opt.build_window_placement(slicing, bound as usize) else {
            continue;
        };
        if plan.stock_pieces.len() > max_count {
            continue;
        }
        let mut ids = plan
            .stock_pieces
            .iter()
            .flat_map(|b| &b.cut_pieces)
            .map(|p| p.external_id.unwrap_or(usize::MAX))
            .collect::<Vec<_>>();
        ids.sort_unstable();
        if ids.into_iter().eq(0..n) {
            consider(build_solutions(&plan, &input), n, &mut max_count);
        }
    }
    if placed < n {
        if let Some(done) = fill_holes(&input, best.as_deref().unwrap_or(incumbent), gap, slicing) {
            return Some(done);
        }
    }
    best
}

// If no complete allocation is available, insert pending copies into
// existing gaps. Never swap a placed instance for a more convenient
// one. The order and sheet IDs of the incumbent are preserved.
fn fill_holes(
    input: &PreparedInput,
    base: &[Solution],
    gap: f64,
    slicing: bool,
) -> Option<Vec<Solution>> {
    let have = base
        .iter()
        .flat_map(|s| &s.placements)
        .map(|p| (p.item_id.as_str(), p.instance))
        .collect::<std::collections::HashSet<_>>();
    let mut pending = input
        .instance_map
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (!have.contains(&(p.item_id.as_str(), p.instance))).then_some(i))
        .collect::<Vec<_>>();
    if pending.is_empty()
        || base
            .iter()
            .any(|s| !crate::packing::valid_sheet(s, gap, slicing))
    {
        return None;
    }
    pending.sort_by_key(|&i| area(input.cut_pieces[i].width, input.cut_pieces[i].length));
    let mut sheets = base.to_vec();
    let mut budget = 120_000usize;
    let mut changed = false;
    'piece: for i in pending {
        let c = &input.cut_pieces[i];
        let info = &input.instance_map[i];
        if crate::admission::cancelled() {
            return None;
        }
        for sheet in &mut sheets {
            let w = usable_width_mm(sheet);
            let h = usable_height_mm(sheet);
            for rot in [false, true] {
                if rot && (!c.can_rotate || c.width == c.length) {
                    break;
                }
                let (dx, dy) = if rot {
                    (from_units(c.length), from_units(c.width))
                } else {
                    (from_units(c.width), from_units(c.length))
                };
                if dx + gap > w + 1e-7 || dy + gap > h + 1e-7 {
                    continue;
                }
                let mut a = Placement {
                    item_id: info.item_id.clone(),
                    instance: info.instance,
                    x_mm: 0.,
                    y_mm: 0.,
                    width_mm: dx,
                    height_mm: dy,
                    rotated: rot,
                    pattern_direction: info.pattern_direction,
                };
                let len = sheet.placements.len();
                for y in 0..=len {
                    a.y_mm = if y == 0 {
                        0.
                    } else {
                        let q = &sheet.placements[y - 1];
                        q.y_mm + q.height_mm + gap
                    };
                    if a.y_mm + dy > h + 1e-7 {
                        continue;
                    }
                    for x in 0..=len {
                        a.x_mm = if x == 0 {
                            0.
                        } else {
                            let q = &sheet.placements[x - 1];
                            q.x_mm + q.width_mm + gap
                        };
                        if budget < len {
                            break 'piece;
                        }
                        budget -= len;
                        if a.x_mm + dx > w + 1e-7
                            || sheet
                                .placements
                                .iter()
                                .any(|q| !crate::packing::separated(q, &a, gap))
                        {
                            continue;
                        }
                        sheet.placements.push(a);
                        if !slicing || crate::packing::sliceable(&sheet.placements, gap) {
                            changed = true;
                            continue 'piece;
                        }
                        a = sheet.placements.pop()?;
                    }
                }
            }
        }
    }
    (changed
        && sheets
            .iter()
            .all(|s| crate::packing::valid_sheet(s, gap, slicing)))
    .then_some(sheets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_assignment_matches_exhaustive_search_with_quotas() {
        let cost = [19, 40, 13];
        for a in 1..8 {
            for b in 1..8 {
                for c in 1..8 {
                    let masks = [a, b, c];
                    for limited in 0..8 {
                        let caps = [0, 1, 2].map(|i| 1 + ((limited >> i) & 1usize));
                        let order = [2, 0, 1].map(|i| (i, caps[i]));
                        let feasible = |ids: &[usize]| {
                            (0..3).all(|i| {
                                masks[i] & (1u16 << ids[i]) != 0
                                    && ids.iter().filter(|&&id| id == i).count() <= caps[i]
                            })
                        };
                        let value = |ids: &[usize]| ids.iter().map(|&i| cost[i]).sum::<usize>();
                        let optimal = (0usize..27)
                            .map(|k| [k % 3, k / 3 % 3, k / 9])
                            .filter(|ids| feasible(ids))
                            .map(|ids| value(&ids))
                            .min();
                        let result = assign(&masks, &order).map(|ids| {
                            assert!(feasible(&ids));
                            value(&ids)
                        });
                        assert_eq!(optimal, result);
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn mixed_recovery_pays_only_for_unused_area_and_never_opens_a_sheet() {
        let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
            "units":"mm",
            "params":{"layout_mode":"nested","kerf_mm":0,"spacing_mm":0,
                      "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                      "seed":12,"objective":"min_waste","engine":"heuristic","include_svg":false},
            "stock":[{"id":"small","width_mm":1000,"height_mm":1000,"qty":1},
                     {"id":"large","width_mm":1600,"height_mm":1000}],
            "items":[{"id":"p","width_mm":800,"height_mm":1000,"qty":2,
                      "rotation":"forbid","pattern_direction":"none"}]
        }))
        .unwrap();
        let partial = optimize_request_internal(&req, &AppConfig::from_env(), SolveMode::Default)
            .await
            .unwrap();
        assert_eq!(partial.solutions.len(), 1);
        assert_eq!(partial.unplaced_items.len(), 1);
        let full = improve(&req, &partial.solutions).unwrap();
        assert_eq!(full.len(), 1);
        assert_eq!(full[0].stock_id, "large");
        assert_eq!(full[0].placements.len(), 2);
        assert_eq!(waste_units(&full), Some(0));

        // A 1500 x 1800 sheet can hold one part. Splitting the job
        // between two smaller sheets would also reduce actual waste,
        // but the recovery is limited to one sheet.
        req.stock[0].qty = Some(2);
        req.stock[1].width_mm = 1500.;
        req.stock[1].height_mm = 1800.;
        req.stock[1].qty = Some(1);
        let mut old = partial.solutions;
        old[0].width_mm = 1500.;
        old[0].height_mm = 1800.;
        old[0].stock_id = "large".into();
        let chosen = improve(&req, &old).unwrap();
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].stock_id, "small");
        assert_eq!(chosen[0].placements.len(), 1);
    }

    #[tokio::test]
    async fn mixed_pending_copies_fill_a_hole_without_sacrificing_an_instance() {
        let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
            "units":"mm",
            "params":{"layout_mode":"guillotine","kerf_mm":5,"spacing_mm":0,
                      "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                      "seed":12,"objective":"min_waste","engine":"heuristic","include_svg":false},
            "stock":[{"id":"small","width_mm":1000,"height_mm":1000,"qty":1}],
            "items":[{"id":"p","width_mm":595,"height_mm":990,"qty":1,
                      "rotation":"forbid","pattern_direction":"none"}]
        }))
        .unwrap();
        let old = optimize_request_internal(&req, &AppConfig::from_env(), SolveMode::Default)
            .await
            .unwrap();
        let mut second = req.stock[0].clone();
        second.id = "taller".into();
        second.height_mm = 1100.;
        req.stock.push(second);
        let mut row = req.items[0].clone();
        row.qty = 2;
        row.width_mm = 400.;
        req.items.push(row);
        let added = improve(&req, &old.solutions).unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].stock_id, "small");
        assert!(crate::packing::valid_sheet(&added[0], 5., true));
        let ps = &added[0].placements;
        assert_eq!(ps.len(), 2);
        assert_eq!((ps[0].instance, ps[0].width_mm), (1, 595.));
        assert_eq!(
            (ps[1].instance, ps[1].x_mm, ps[1].width_mm),
            (2, 600., 400.)
        );
    }

    #[tokio::test]
    async fn mixed_retry_before_reassignment_keeps_the_cheaper_stock() {
        for mode in ["nested", "guillotine"] {
            let req: OptimizeRequest = serde_json::from_value(serde_json::json!({
                "units":"mm",
                "params":{
                    "layout_mode":mode,"kerf_mm":0,"spacing_mm":0,
                    "trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
                    "seed":12,"objective":"min_waste","engine":"heuristic","retry_strategy":"smart",
                    "ga_profile":"fast","ga_override":{"epochs":1},"restarts":1,
                    "time_limit_ms":500,"max_retry_attempts":2,"include_svg":false
                },
                "stock":[{"id":"small","width_mm":1000,"height_mm":1000},
                         {"id":"large","width_mm":3000,"height_mm":1000}],
                "items":[{"id":"p","width_mm":800,"height_mm":1000,"qty":2,
                          "rotation":"forbid","pattern_direction":"none"}]
            }))
            .unwrap();
            let (response, _) = optimize_with_smart_retry(&req, &AppConfig::from_env(), 2)
                .await
                .unwrap();
            assert_eq!(response.summary.used_stock_count, 2);
            assert_eq!(response.summary.total_waste_area_mm2, 400_000.);
            assert_eq!(response.summary.retry.unwrap().attempts, 2);
        }
    }
}
