//! Refine independent windows of whole sheets. Keep each stock type's
//! original inventory, material and remaining sheet indices separate.

use super::{
    optimize, search::Search, sliceable, valid_sheet, Layout, LayoutMode, OptimizeRequest, Problem,
    Solution, MAX_PARTS,
};
use std::collections::HashSet;

const MAX_WINDOWS: usize = 12;

// Very large, densely filled sheets cannot be split into independent
// windows. Use only a linear number of records and bounded constructive
// trials, without subset search or individual piece reinsertion.
const REPAIR_LIMIT: usize = 4096;

fn repair(
    req: &OptimizeRequest,
    incumbent: &[Solution],
    budget: &mut usize,
    spare: Option<Solution>,
) -> Option<Vec<Solution>> {
    let (problem, old) = Problem::read_up_to(req, incumbent, None, &[], REPAIR_LIMIT)?;
    let expanded;
    let slots = if let Some(extra) = spare {
        expanded = incumbent.iter().cloned().chain([extra]).collect::<Vec<_>>();
        expanded.as_slice()
    } else {
        incumbent
    };
    let mut search = Search::new(problem.parts.len(), *budget);
    let mut layout = Layout::default();
    for index in 0..24 {
        if crate::admission::cancelled() || search.budget == 0 {
            break;
        }
        let fits = search.construct(
            &problem.parts,
            problem.board,
            index,
            true,
            slots.len(),
            &mut layout,
        );
        *budget = search.budget;
        if fits {
            return problem.emit(&layout, slots, &old);
        }
    }
    None
}

// A legacy merge of free rectangles may give a pattern that has no
// full cut at all. Only after exhausting the original sheet count, try
// one extra sheet from the actual order. Never run this on a subwindow:
// its neighbours may already consume every remaining copy of that stock.
pub(super) fn with_spare(req: &OptimizeRequest, incumbent: &[Solution]) -> Option<Vec<Solution>> {
    let base = incumbent.first()?;
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    if incumbent.iter().map(|s| s.placements.len()).sum::<usize>() > REPAIR_LIMIT
        || incumbent.iter().all(|s| sliceable(&s.placements, gap))
    {
        return None;
    }
    let spare = req.stock.iter().find_map(|stock| {
        if stock.width_mm != base.width_mm || stock.height_mm != base.height_mm {
            return None;
        }
        let index = incumbent
            .iter()
            .filter(|s| s.stock_id == stock.id)
            .map(|s| s.index)
            .max()
            .map_or(Some(0), |last| last.checked_add(1))?;
        if stock.qty.is_some_and(|qty| qty > 0 && index >= qty) {
            return None;
        }
        Some(Solution {
            stock_id: stock.id.clone(),
            index,
            width_mm: stock.width_mm,
            height_mm: stock.height_mm,
            trim_mm: base.trim_mm,
            placements: Vec::new(),
        })
    })?;
    repair(req, incumbent, &mut 4_000_000, Some(spare))
}

pub(super) fn improve(req: &OptimizeRequest, incumbent: &[Solution]) -> Option<Vec<Solution>> {
    let slicing =
        req.params.layout_mode.unwrap_or(LayoutMode::Guillotine) == LayoutMode::Guillotine;
    let gap = req.params.kerf_mm + req.params.spacing_mm;
    let mut repair_budget = 4_000_000;
    let mut remaining = MAX_WINDOWS;
    let mut updated = None;
    for stock in &req.stock {
        let group = incumbent
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.stock_id == stock.id).then_some(i))
            .collect::<Vec<_>>();
        let mut order = group.clone();
        let large_repair = slicing
            && repair_budget > 0
            && group.iter().any(|&i| {
                let ps = &incumbent[i].placements;
                ps.len() > MAX_PARTS && ps.len() <= REPAIR_LIMIT && !sliceable(ps, gap)
            });
        if slicing && !large_repair {
            // Adjacent sheets often repeat an identical, hard-to-cut
            // pattern. Interleave them to vary the mix of available parts.
            let parts: usize = group.iter().map(|&i| incumbent[i].placements.len()).sum();
            let stride = parts.div_ceil(MAX_PARTS);
            if stride > 1 {
                order.sort_by_key(|&i| i % stride);
            }
        }
        let limit = if large_repair {
            REPAIR_LIMIT
        } else {
            MAX_PARTS
        };
        let mut pending = &order[..];
        while !pending.is_empty() && remaining > 0 {
            let mut n = 0;
            let len = pending
                .iter()
                .take_while(|&&i| {
                    n += incumbent[i].placements.len();
                    n <= limit
                })
                .count();
            let (window, rest) = pending.split_at(len.max(1));
            pending = rest;
            if len == 0 || (len == 1 && incumbent[window[0]].placements.len() < 2) {
                continue;
            }
            remaining -= 1;
            let chunk = window
                .iter()
                .map(|&i| incumbent[i].clone())
                .collect::<Vec<_>>();
            let ids = chunk
                .iter()
                .flat_map(|s| &s.placements)
                .map(|p| p.item_id.as_str())
                .collect::<HashSet<_>>();
            let sub = OptimizeRequest {
                units: req.units.clone(),
                params: req.params.clone(),
                stock: vec![stock.clone()],
                items: req
                    .items
                    .iter()
                    .filter(|i| ids.contains(i.id.as_str()))
                    .cloned()
                    .collect(),
            };
            let replacement = if large_repair
                && chunk.iter().map(|s| s.placements.len()).sum::<usize>() > MAX_PARTS
            {
                if repair_budget == 0 || chunk.iter().all(|s| sliceable(&s.placements, gap)) {
                    continue;
                }
                repair(&sub, &chunk, &mut repair_budget, None)
            } else {
                optimize(&sub, &chunk, None, &[])
            };
            let Some(replacement) = replacement else {
                continue;
            };
            let slots = updated
                .get_or_insert_with(|| incumbent.iter().cloned().map(Some).collect::<Vec<_>>());
            let mut sheets = replacement.into_iter();
            for &i in window {
                slots[i] = sheets.next();
            }
        }
        if let Some(slots) = &mut updated {
            // A saved sheet can be anywhere in a window. Compact just the
            // indices of its stock type, without reordering other stock.
            let mut indices = group.iter().map(|&i| incumbent[i].index);
            for &i in &group {
                if let Some(sheet) = &mut slots[i] {
                    sheet.index = indices.next()?;
                }
            }
        }
        if remaining == 0 {
            break;
        }
    }
    let output = updated?.into_iter().flatten().collect::<Vec<_>>();
    output
        .iter()
        .all(|s| valid_sheet(s, gap, slicing))
        .then_some(output)
}
