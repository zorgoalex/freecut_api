//! Move a part within a sheet or between sheets after the global
//! packing search. At equal sheet count the aggregate offcuts, the
//! weakest sheet's fill and the connectivity checks must all pass.
use super::{swap_axes, transpose, Side, Table};
use crate::packing::{
    area, feed_dominates, geometry::through_cuts, CutQuality, Goal, Layout, Placed, Problem, Rect,
    Score,
};
use std::cell::OnceCell;
use std::cmp::Reverse;

pub(in crate::packing) fn improve(
    p: &Problem,
    current: &Layout,
    quality: CutQuality,
) -> Option<Layout> {
    let (budget, rounds, both_axes) = match (&p.goal, quality) {
        (Goal::Sheet { .. }, CutQuality::Max) => (60_000, 5, true),
        (Goal::Sheet { .. }, CutQuality::Balanced) => (1_500, 1, false),
        (Goal::Feed { explicit: false }, _) => (4_500, 2, false),
        _ => return None,
    };
    if !(1..=32).contains(&current.ends.len()) || !(2..=128).contains(&current.placed.len()) {
        return None;
    }
    let mut table = Table {
        board: p.board,
        parts: &p.parts,
        budget,
        sites: Vec::new(),
        stops: Vec::new(),
    };
    // Rectangles already include one trailing gap. On the saw keep
    // this gap on the full edge, including near corners.
    if p.slicing() {
        table.board.gap = 0;
    }
    let mut result = None;
    for transposed in [false, true] {
        if transposed {
            if !both_axes {
                break;
            }
            std::mem::swap(&mut table.board.w, &mut table.board.h);
            table.budget = budget;
        }
        for _ in 0..rounds {
            if table.budget == 0 || crate::admission::cancelled() {
                break;
            }
            let old = result.as_ref().unwrap_or(current);
            let Some(better) = table.relocate(p, old, transposed) else {
                break;
            };
            result = Some(better);
        }
    }
    result
}

impl Table<'_> {
    fn relocate(&mut self, p: &Problem, old: &Layout, transposed: bool) -> Option<Layout> {
        let mut rows = old.sheets().map(<[_]>::to_vec).collect::<Vec<_>>();
        if transposed {
            transpose(&mut rows);
        }
        let mut cuts = self.openings(&rows, Side::Left);
        if cuts.is_empty() || self.budget == 0 {
            return None;
        }
        let gap = p.board.gap;
        let net = |pos: &Placed| area(pos.rect.width() - gap, pos.rect.height() - gap);
        // Dilating by half the clearance leaves disjoint interiors.
        // Inscribe a 12-gon in the four round corners taken together.
        // Its area is 3/4 of the gap square. This gives a cheap lower
        // bound on the space required, exact for square saw clearances.
        let relief = area(self.board.gap, self.board.gap).div_ceil(4);
        let cost = |pos: &Placed| area(pos.rect.width(), pos.rect.height()) - relief;
        let capacity = area(self.board.w, self.board.h);
        let mut spare = Vec::with_capacity(rows.len());
        let mut used = Vec::with_capacity(rows.len());
        for row in &rows {
            spare.push(capacity.saturating_sub(row.iter().map(cost).sum()));
            used.push(row.iter().map(net).sum::<u64>());
        }
        // Try large pieces on lightly filled sheets first.
        cuts.sort_by_key(|c| (used[c.load], Reverse(net(&c.piece))));
        let mut scratch = Vec::new();
        let initial = Score::measure(p, old, &mut scratch);
        let mut best = None::<Score>;
        let mut winner = None;
        let mut trial = Layout::default();
        let baseline = OnceCell::new();
        let mut checks = 32;
        for cut in cuts {
            for (dest, row) in rows.iter().enumerate() {
                if self.budget == 0 || checks == 0 {
                    return winner;
                }
                let target = if dest == cut.load {
                    if cut.rest.is_empty() {
                        continue;
                    }
                    &cut.rest
                } else {
                    if spare[dest] < cost(&cut.piece) {
                        continue;
                    }
                    row
                };
                let Some(pos) = self.place(target, cut.piece) else {
                    continue;
                };
                self.budget = self.budget.saturating_sub(old.placed.len() + 1);
                trial.placed.clear();
                trial.ends.clear();
                for (i, sheet) in rows.iter().enumerate() {
                    let source = if i == cut.load { &cut.rest } else { sheet };
                    if source.is_empty() && i != dest {
                        continue;
                    }
                    trial.placed.extend_from_slice(source);
                    if i == dest {
                        trial.placed.push(pos);
                    }
                    trial.ends.push(trial.placed.len());
                }
                if transposed {
                    swap_axes(&mut trial.placed);
                }
                let score = Score::measure(p, &trial, &mut scratch);
                if !score.eligible(initial, &p.goal, false)
                    || best.is_some_and(|s| score.rank(initial) >= s.rank(initial))
                    || (matches!(p.goal, Goal::Feed { .. })
                        && score.sheets == initial.sheets
                        && !feed_dominates(&trial, old))
                {
                    continue;
                }
                checks -= 1;
                if p.slicing() && !can_cut(&trial, &mut scratch) {
                    continue;
                }
                if p.protect_offcuts(old, &trial, &baseline) {
                    best = Some(score);
                    winner = Some(trial.clone());
                }
            }
        }
        winner
    }
}

fn can_cut(layout: &Layout, scratch: &mut Vec<Rect>) -> bool {
    layout.sheets().all(|row| {
        scratch.clear();
        scratch.extend(row.iter().map(|pos| pos.rect));
        through_cuts(scratch, &|r, horizontal| {
            if horizontal {
                (r.y, r.bottom)
            } else {
                (r.x, r.right)
            }
        })
    })
}
