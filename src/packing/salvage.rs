//! Largest bottom-right rectangle that can be kept as a separate
//! piece of stock after through cuts. The input sheet is cuttable.
//! The cutting gap is already included in every right and bottom edge.

use super::{area, Board, Placed, Rect};

/// Choose the first gap in the projections of the remaining pieces.
/// The returned index also identifies the coordinate of this cut.
fn first(parts: &[Rect], x: u32, y: u32, across: bool) -> Option<usize> {
    let mut end = 0;
    let mut edge = None;
    for (i, r) in parts.iter().enumerate() {
        if r.x < x || r.y < y {
            continue;
        }
        let (a, b) = if across {
            (r.y, r.bottom)
        } else {
            (r.x, r.right)
        };
        if edge.is_some() && a >= end {
            break;
        }
        if b > end {
            end = b;
            edge = Some(i + 1);
        }
    }
    edge
}

pub(super) fn recoverable(board: Board, parts: &[Placed]) -> u64 {
    let mut by_x = parts.iter().map(|p| p.rect).collect::<Vec<_>>();
    let upper = board.corner(&mut by_x).1;
    if upper == 0 || parts.len() < 2 {
        return upper;
    }

    // Strips beyond the last padded edge need a single cut. Often
    // one of these already attains the unrestricted corner bound.
    let w = board.w - board.gap;
    let h = board.h - board.gap;
    let bottom = by_x.iter().map(|r| r.bottom).max().unwrap();
    let mut best = area(w.saturating_sub(by_x[0].right), h).max(area(w, h.saturating_sub(bottom)));
    if best == upper {
        return best;
    }

    // Only the path to the offcut leaf matters. Every cut peels a
    // group from the left or top. A later cut on the same axis can
    // always start with the first clear gap: restricting a cut tree to
    // a subset of its leaves preserves cuttability on both sides.
    // Once two edges are fixed, the remaining group is independent
    // of the order of previous cuts. Visit at most (n + 1)^2 states.
    let mut by_y = by_x.clone();
    by_x.sort_unstable_by_key(|r| r.x);
    by_y.sort_unstable_by_key(|r| r.y);
    let stride = parts.len() + 1;
    let mut seen = vec![false; stride * stride];
    let mut stack = vec![(0usize, 0usize)];
    while let Some((i, j)) = stack.pop() {
        if seen[i * stride + j] {
            continue;
        }
        seen[i * stride + j] = true;
        let x = if i == 0 { 0 } else { by_x[i - 1].right };
        let y = if j == 0 { 0 } else { by_y[j - 1].bottom };
        let available = area(w.saturating_sub(x), h.saturating_sub(y));
        if available <= best {
            continue;
        }
        if let Some(next) = first(&by_x, x, y, false) {
            stack.push((next, j));
            if let Some(next) = first(&by_y, x, y, true) {
                stack.push((i, next));
            }
        } else {
            best = available;
            if best == upper {
                break;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packing::{geometry::through_cuts, Goal, Layout, Problem, Score};
    use std::cell::OnceCell;

    fn sheet(parts: Vec<Rect>) -> Layout {
        Layout {
            ends: vec![parts.len()],
            placed: parts
                .into_iter()
                .enumerate()
                .map(|(id, rect)| Placed {
                    id,
                    rect,
                    rotated: false,
                })
                .collect(),
        }
    }

    #[test]
    fn tightening_the_box_can_force_a_cut_through_the_offcut() {
        let board = Board {
            w: 103,
            h: 103,
            gap: 3,
        };
        let candidate = |y| {
            sheet(vec![
                Rect {
                    x: 0,
                    y: 0,
                    right: 45,
                    bottom: 57,
                },
                Rect {
                    x: 45,
                    y: 0,
                    right: 95,
                    bottom: 60,
                },
                Rect {
                    x: 0,
                    y,
                    right: 20,
                    bottom: y + 42,
                },
            ])
        };
        // The small lower piece fits at y=57. This hides the cut at
        // y=60 behind it, forcing a vertical cut at x=45 first.
        let old = candidate(60);
        let new = candidate(57);
        let problem = Problem {
            board,
            goal: Goal::Sheet {
                slicing: true,
                protect_lead: true,
            },
            transpose: false,
            parts: Vec::new(),
            source: Vec::new(),
        };
        let score = |l| Score::measure(&problem, l, &mut Vec::new());
        assert_eq!(score(&old).usable_corner, 80 * 40);
        assert_eq!(score(&new).usable_corner, 80 * 40);
        assert!(score(&new).bbox < score(&old).bbox);
        assert_eq!(recoverable(board, &old.placed), 80 * 40);
        assert_eq!(recoverable(board, &new.placed), 55 * 40);
        assert!(!problem.protect_offcuts(&old, &new, &OnceCell::new()));
    }

    // Independent check: add the prospective offcut as a real piece
    // and try a full cut tree at every candidate pair of edge coordinates.
    fn exhaustive(board: Board, rs: &[Rect]) -> u64 {
        let w = board.w - board.gap;
        let h = board.h - board.gap;
        let mut best = 0;
        for x in std::iter::once(0)
            .chain(rs.iter().map(|r| r.right))
            .filter(|&x| x < w)
        {
            for y in std::iter::once(0)
                .chain(rs.iter().map(|r| r.bottom))
                .filter(|&y| y < h)
            {
                let mut trial = rs.to_vec();
                trial.push(Rect {
                    x,
                    y,
                    right: board.w,
                    bottom: board.h,
                });
                if through_cuts(&mut trial, &|r, across| {
                    if across {
                        (r.y, r.bottom)
                    } else {
                        (r.x, r.right)
                    }
                }) {
                    best = best.max(area(w - x, h - y));
                }
            }
        }
        best
    }

    #[test]
    fn offcut_paths_match_exhaustive_cut_trees() {
        let mut state = 93u32;
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state >> 8
        };
        for gap in [0, 3, 11] {
            let board = Board {
                w: 380 + gap,
                h: 247 + gap,
                gap,
            };
            for n in 1..=12 {
                for _ in 0..15 {
                    let mut row = vec![Rect {
                        x: 0,
                        y: 0,
                        right: board.w,
                        bottom: board.h,
                    }];
                    while row.len() < n {
                        let i = row
                            .iter()
                            .enumerate()
                            .max_by_key(|(_, p)| p.area())
                            .unwrap()
                            .0;
                        let p = row.swap_remove(i);
                        let pad = gap + 1;
                        if p.width() > p.height() {
                            let x = p.x + pad + next() % (p.width() - pad * 2 + 1);
                            row.extend([Rect { right: x, ..p }, Rect { x, ..p }]);
                        } else {
                            let y = p.y + pad + next() % (p.height() - pad * 2 + 1);
                            row.extend([Rect { bottom: y, ..p }, Rect { y, ..p }]);
                        }
                    }
                    // Vary the unused margins without breaking any cut.
                    for r in &mut row {
                        r.right -= next() % (r.width() - gap);
                        r.bottom -= next() % (r.height() - gap);
                        r.x += next() % (r.width() - gap);
                        r.y += next() % (r.height() - gap);
                    }
                    let expected = exhaustive(board, &row);
                    assert_eq!(recoverable(board, &sheet(row).placed), expected);
                }
            }
        }
    }
}
