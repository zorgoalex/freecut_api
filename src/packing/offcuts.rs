//! Single-sheet refinements for reusable offcuts. Preserve sheet
//! membership and pattern direction. Only permitted rotations may change.
use super::{
    area, geometry::through_cuts, reinsert, search::Search, Board, Goal, Layout, Placed, Problem,
    Rect, Score,
};
use std::cell::OnceCell;

// A final single-sheet change must preserve the previous shape metrics
// and the length of edges separated by exactly the required gap.
pub(super) fn select(
    p: &Problem,
    old: &Layout,
    enumerate: impl FnOnce(Score, &mut dyn FnMut(&Layout)),
) -> Option<Layout> {
    let mut scratch = Vec::new();
    let score = Score::measure(p, old, &mut scratch);
    let mut best = score;
    let mut choice = None;
    let baseline = OnceCell::new();
    let contact = OnceCell::new();
    enumerate(score, &mut |layout| {
        let next = Score::measure(p, layout, &mut scratch);
        if next.keeps_offcuts(score)
            && next.feed <= score.feed
            && next.marks <= score.marks
            && next.rank(score) < best.rank(score)
            && reinsert::shared(&layout.placed, p.board.gap)
                >= *contact.get_or_init(|| reinsert::shared(&old.placed, p.board.gap))
            && p.preserves_regions(old, layout, &baseline)
        {
            best = next;
            choice = Some(layout.clone());
        }
    });
    choice
}

// A pair of padded rectangles that cannot be stacked in the available
// height needs the sum of its widths. Try both orientations for each
// movable part. This bound is local to the rectangular strip solver.
fn min_width(rows: &[super::Part], other: u32, turned: bool) -> u32 {
    let pose = |i: usize, rotate: bool| {
        let p = rows[i];
        if rotate && !p.rotate {
            return None;
        }
        let (w, h) = if turned != rotate {
            (p.h, p.w)
        } else {
            (p.w, p.h)
        };
        (h <= other).then_some((w, h))
    };
    let mut lower = 0;
    for i in 0..rows.len() {
        let mut best = u32::MAX;
        for a in [false, true] {
            if let Some((w, _)) = pose(i, a) {
                best = best.min(w);
            }
        }
        lower = lower.max(best);
        if rows.len() <= 12 {
            for j in 0..i {
                let mut best = u32::MAX;
                for a in [false, true] {
                    let Some((w, h)) = pose(i, a) else {
                        continue;
                    };
                    for b in [false, true] {
                        let Some((u, v)) = pose(j, b) else {
                            continue;
                        };
                        let need = if h + v <= other { w.max(u) } else { w + u };
                        best = best.min(need);
                    }
                }
                lower = lower.max(best);
            }
        }
    }
    lower
}

/// Try freeing a continuous strip on a sparsely occupied sheet. The
/// temporary limits only guide construction. Measure and validate each
/// alternative against the full original sheet, including the cutting gap.
pub(super) fn reserve_strip(p: &Problem, row: &Layout, budget: &mut usize) -> Option<Layout> {
    let n = row.placed.len();
    if *budget == 0 || !(3..=32).contains(&n) || matches!(p.goal, Goal::Feed { explicit: true }) {
        return None;
    }
    let board = p.board;
    let capacity = area(board.w, board.h);
    let used = row.placed.iter().map(|z| z.rect.area()).sum::<u64>();
    // Padded rectangles can overlap at a diagonal in a free layout.
    // The full-strip constructions here always require the padded area.
    if used >= capacity || used * 100 >= capacity * 84 {
        return None;
    }
    let parts = row.placed.iter().map(|z| p.parts[z.id]).collect::<Vec<_>>();
    select(p, row, |old, offer| {
        let mut search = Search::new(n, *budget);
        let mut strip = Layout::default();
        let mut list = [board; 12];
        let mut len = 0;
        for along_y in [false, true] {
            let (side, other) = if along_y {
                (board.h, board.w)
            } else {
                (board.w, board.h)
            };
            let lower = used.div_ceil(u64::from(other));
            let free = old.corner.div_ceil(u64::from(other - board.gap));
            let upper = u64::from(side) - free;
            if lower > upper {
                continue;
            }
            let minimum = lower.max(min_width(&parts, other, along_y) as u64);
            let mut last = 0;
            for extra in [0, 1, 10, 22, 32, 48] {
                let span = if extra == 0 {
                    upper
                } else if extra == 1 {
                    minimum
                } else {
                    lower * (100 + extra) / 100
                };
                if (extra != 0 && span >= upper) || span == last || span < minimum {
                    continue;
                }
                last = span;
                let mut trial = board;
                if along_y {
                    trial.h = span as u32;
                } else {
                    trial.w = span as u32;
                }

                list[len] = trial;
                len += 1;
            }
        }
        if len == 0 {
            return;
        }
        for index in 0..12 {
            for &trial in &list[..len] {
                if search.budget == 0 {
                    *budget = 0;
                    return;
                }
                if !search.construct(&parts, trial, index, p.slicing(), 1, &mut strip) {
                    continue;
                }
                for z in &mut strip.placed {
                    z.id = row.placed[z.id].id;
                }
                // A successful placement also pays for the quadratic
                // compaction and comparison on the original sheet.
                search.budget = search.budget.saturating_sub(n * n);
                strip.align_offcuts(board);
                strip.compact_sheet(p);
                offer(&strip);
            }
        }
        *budget = search.budget;
    })
}

pub(super) fn extent(row: &[Placed], board: Board) -> Rect {
    let mut bounds = Rect {
        x: board.w,
        y: board.h,
        right: 0,
        bottom: 0,
    };
    for p in row {
        let r = p.rect;
        bounds.x = bounds.x.min(r.x);
        bounds.y = bounds.y.min(r.y);
        bounds.right = bounds.right.max(r.right);
        bounds.bottom = bounds.bottom.max(r.bottom);
    }
    bounds
}

// Reflect each part's position within the occupied envelope. This does
// not mirror the part itself, or change the clearance between any pair.
fn transform(r: Rect, bounds: Rect, flip: u8) -> Rect {
    let x = if flip & 1 == 0 {
        r.x - bounds.x
    } else {
        bounds.right - r.right
    };
    let y = if flip & 2 == 0 {
        r.y - bounds.y
    } else {
        bounds.bottom - r.bottom
    };
    Rect {
        x,
        y,
        right: x + r.width(),
        bottom: y + r.height(),
    }
}

impl Layout {
    pub(super) fn align_offcuts(&mut self, board: Board) -> bool {
        let mut start = 0;
        let mut scratch = Vec::new();
        let mut changed = false;
        for &end in &self.ends {
            let row = &mut self.placed[start..end];
            start = end;
            if row.len() < 2 {
                continue;
            }
            let bounds = extent(row, board);
            scratch.clear();
            scratch.extend(row.iter().map(|p| p.rect));
            let baseline = board.corner(&mut scratch);
            let mut best = baseline;
            let mut winner = None;
            let first = u8::from(bounds.x == 0 && bounds.y == 0);
            for flip in first..4 {
                scratch.clear();
                scratch.extend(row.iter().map(|p| transform(p.rect, bounds, flip)));
                let candidate = board.corner(&mut scratch);
                if candidate > best && candidate.1 >= baseline.1 {
                    best = candidate;
                    winner = Some(flip);
                }
            }
            if let Some(flip) = winner {
                for p in row {
                    p.rect = transform(p.rect, bounds, flip);
                }
                changed = true;
            }
        }
        changed
    }

    /// Compact a single sheet in both axis orders. Only a fixed number
    /// of quadratic sweeps are allowed, even on very large orders.
    pub(super) fn compact_sheet(&mut self, problem: &Problem) -> bool {
        if self.ends.len() != 1
            || !(2..=48).contains(&self.placed.len())
            || matches!(problem.goal, Goal::Feed { explicit: true })
        {
            return false;
        }
        let bounds = extent(&self.placed, problem.board);
        let mut order = (0..self.placed.len()).collect::<Vec<_>>();
        let mut scratch = Vec::with_capacity(order.len());
        let initial = Score::measure(problem, self, &mut scratch);
        let mut best = initial;
        let mut trial = self.clone();
        let mut selected = Vec::new();
        // A through cut needs the whole clearance on its cutting axis.
        let diagonal_gap = if problem.slicing() {
            0
        } else {
            problem.board.gap
        };
        for flip in 0..4 {
            for axis in [false, true] {
                for (p, original) in trial.placed.iter_mut().zip(&self.placed) {
                    p.rect = transform(original.rect, bounds, flip);
                }
                if !slide(&mut trial.placed, &mut order, axis, diagonal_gap)
                    || !slide(&mut trial.placed, &mut order, !axis, diagonal_gap)
                {
                    continue;
                }
                let score = Score::measure(problem, &trial, &mut scratch);
                // Membership is fixed. Even in film mode, a slide cannot
                // lose either offcut, expand the envelope, or add feed.
                if score.feed > initial.feed
                    || score.bbox > initial.bbox
                    || score.corner < initial.corner
                    || score.usable_corner < initial.usable_corner
                    || score.rank(initial) >= best.rank(initial)
                {
                    continue;
                }
                if problem.slicing()
                    && !through_cuts(&mut scratch, &|r, horizontal| {
                        if horizontal {
                            (r.y, r.bottom)
                        } else {
                            (r.x, r.right)
                        }
                    })
                {
                    continue;
                }
                selected.clone_from(&trial.placed);
                best = score;
            }
        }
        if selected.is_empty() {
            return false;
        }
        self.placed = selected;
        true
    }
}

// The two projections overlap after padding. If the physical edges
// are still separated on the other axis, reserve the missing leg of
// the Euclidean clearance. Round up to a whole micron.
pub(super) fn stop_at(edge: u32, padded_overlap: u32, gap: u32) -> u32 {
    if padded_overlap >= gap {
        return edge;
    }
    let distance = u64::from(gap - padded_overlap);
    let square = u64::from(gap).pow(2) - distance * distance;
    let leg = square.isqrt();
    edge - gap + leg as u32 + u32::from(leg * leg != square)
}

// Move as far as the earlier pieces permit, without jumping across them.
pub(super) fn slide(row: &mut [Placed], order: &mut [usize], horizontal: bool, gap: u32) -> bool {
    order.sort_unstable_by_key(|&i| {
        if horizontal {
            row[i].rect.x
        } else {
            row[i].rect.y
        }
    });
    for (j, &i) in order.iter().enumerate() {
        let r = row[i].rect;
        let mut edge = 0;
        for &earlier in &order[..j] {
            let p = row[earlier].rect;
            if horizontal {
                if r.y < p.bottom && p.y < r.bottom {
                    edge = edge.max(stop_at(p.right, (p.bottom - r.y).min(r.bottom - p.y), gap));
                }
            } else if r.x < p.right && p.x < r.right {
                edge = edge.max(stop_at(p.bottom, (p.right - r.x).min(r.right - p.x), gap));
            }
        }
        if horizontal {
            if edge > r.x {
                return false;
            }
            row[i].rect.right = edge + r.width();
            row[i].rect.x = edge;
        } else {
            if edge > r.y {
                return false;
            }
            row[i].rect.bottom = edge + r.height();
            row[i].rect.y = edge;
        }
    }
    true
}

// Turn a complete arrangement through 90 degrees if the pattern
// allows every necessary rotation. Mirroring the assignment of the
// positions inside its own extent does not mirror a single piece.
pub(super) fn turn(p: &Problem, row: &Layout) -> Option<Layout> {
    if matches!(p.goal, Goal::Feed { explicit: true }) {
        return None;
    }
    if !row
        .placed
        .iter()
        .all(|z| p.parts[z.id].rotate || z.rect.width() == z.rect.height())
    {
        return None;
    }
    let extent = extent(&row.placed, p.board);
    if extent.width() > p.board.h || extent.height() > p.board.w {
        return None;
    }
    let mut trial = row.clone();
    select(p, row, |_, offer| {
        for flip in 0..4 {
            for (dest, src) in trial.placed.iter_mut().zip(&row.placed) {
                let r = transform(src.rect, extent, flip);
                dest.rect = Rect {
                    x: r.y,
                    y: r.x,
                    right: r.bottom,
                    bottom: r.right,
                };
                dest.rotated = src.rotated ^ (r.width() != r.height());
            }
            offer(&trial)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagonal_stops_round_outward_and_keep_full_axis_cuts() {
        // With four units of vertical clearance a three-unit step is
        // sufficient for a five-unit gap. The next case needs sqrt(21).
        assert_eq!(stop_at(55, 1, 5), 53);
        assert_eq!(stop_at(55, 3, 5), 55);
        assert_eq!(stop_at(55, 6, 5), 55);
        assert_eq!(stop_at(55, 1, 0), 55);
        for gap in 1..=64 {
            for overlap in 1..=gap {
                let d = stop_at(100 + gap, overlap, gap) - 100;
                let other = (gap - overlap).pow(2);
                assert!(d * d + other >= gap * gap);
                assert!((d - 1).pow(2) + other < gap * gap);
            }
        }
    }

    #[test]
    fn strip_floor_honors_rotation_locks_on_both_axes() {
        use crate::packing::Part;
        let mut pair = [
            Part {
                w: 4,
                h: 6,
                rotate: false,
            },
            Part {
                w: 5,
                h: 3,
                rotate: false,
            },
        ];
        // With six units available vertically the locked parts must
        // stand side by side. With nine units they can be stacked.
        assert_eq!(min_width(&pair, 5, false), u32::MAX);
        assert_eq!(min_width(&pair, 6, false), 9);
        assert_eq!(min_width(&pair, 9, false), 5);
        assert_eq!(min_width(&pair, 5, true), 9);
        assert_eq!(min_width(&pair, 9, true), 6);
        pair[1].rotate = true;
        assert_eq!(min_width(&pair, 6, false), 7);
        assert_eq!(min_width(&pair, 7, true), 6);
        pair[0].rotate = true;
        assert_eq!(min_width(&pair, 7, false), 6);
        assert_eq!(min_width(&pair, 4, false), 11);
    }
}
