//! Opposite edges of a single sheet or a shorter film band.
//! Fixing the vertical position makes the required horizontal separation
//! of every pair known. At a fixed order use the leftmost admissible x.
//! The caller only accepts a complete load and verifies the physical gap.

use super::{area, stop_at, Board, Goal, Layout, Placed, Problem, Rect};
use crate::packing::{units, Part};
use std::cmp::Reverse;

const MAX: usize = 12;

#[derive(Clone, Copy)]
struct Item {
    id: usize,
    part: Part,
    min_width: u32,
}

struct Rows<'a> {
    board: Board,
    items: Vec<Item>,
    placed: Vec<Placed>,
    budget: &'a mut usize,
}

impl Rows<'_> {
    fn fill(&mut self, pending: u16, remaining: u32, ends: [u32; 2]) -> bool {
        if pending == 0 {
            return true;
        }
        if ends[0] + ends[1] + remaining > 2 * self.board.w {
            return false;
        }
        let board = self.board;
        let mut choices = pending;
        while choices != 0 {
            let i = choices.trailing_zeros() as usize;
            choices &= choices - 1;
            let Item {
                id,
                part,
                min_width,
            } = self.items[i];
            // Equal copies appear consecutively in the sorted list.
            if i > 0 && pending & (1 << (i - 1)) != 0 {
                let p = self.items[i - 1].part;
                if (p.w, p.h, p.rotate) == (part.w, part.h, part.rotate) {
                    continue;
                }
            }
            for rotated in [false, true] {
                if rotated && (!part.rotate || part.w == part.h) {
                    continue;
                }
                let (w, h) = if rotated {
                    (part.h, part.w)
                } else {
                    (part.w, part.h)
                };
                if h > board.h || w > board.w {
                    continue;
                }
                for side in 0..2 {
                    // Mirroring a complete solution exchanges both edges.
                    if side == 1 && (self.placed.is_empty() || h == board.h) {
                        break;
                    }
                    if *self.budget == 0 {
                        return false;
                    }
                    *self.budget -= 1;
                    let mut x = ends[side];
                    if x + w > board.w {
                        continue;
                    }
                    let y = if side == 0 { 0 } else { board.h - h };
                    for p in &self.placed {
                        let r = p.rect;
                        if r.right > x && y < r.bottom && y + h > r.y {
                            x = x.max(stop_at(r.right, (r.bottom - y).min(y + h - r.y), board.gap));
                        }
                    }
                    // Independent moves are emitted in coordinate order.
                    if x + w > board.w
                        || self
                            .placed
                            .last()
                            .is_some_and(|p| (x, y) <= (p.rect.x, p.rect.y))
                    {
                        continue;
                    }
                    let rect = Rect {
                        x,
                        y,
                        right: x + w,
                        bottom: y + h,
                    };
                    self.placed.push(Placed { id, rect, rotated });
                    let mut next = ends;
                    next[side] = rect.right;
                    if self.fill(pending ^ (1 << i), remaining - min_width, next) {
                        return true;
                    }
                    self.placed.pop();
                }
            }
        }
        false
    }
}

fn fit(
    parts: &[Part],
    ids: &[usize],
    mut board: Board,
    transpose: bool,
    budget: &mut usize,
) -> Option<Vec<Placed>> {
    if *budget == 0 || !(3..=MAX).contains(&ids.len()) {
        return None;
    }
    if transpose {
        std::mem::swap(&mut board.w, &mut board.h);
    }
    let mut items = Vec::with_capacity(ids.len());
    let mut remaining = 0;
    for &id in ids {
        let mut part = parts[id];
        if transpose {
            std::mem::swap(&mut part.w, &mut part.h);
        }
        let mut min_width = if part.w <= board.w && part.h <= board.h {
            part.w
        } else {
            u32::MAX
        };
        if part.rotate && part.h <= board.w && part.w <= board.h {
            min_width = min_width.min(part.h);
        }
        if min_width == u32::MAX {
            return None;
        }
        remaining += min_width;
        if remaining > 2 * board.w {
            return None;
        }
        items.push(Item {
            id,
            part,
            min_width,
        });
    }
    items.sort_by_key(|item| {
        let p = item.part;
        Reverse((area(p.w, p.h), p.w, p.h, p.rotate))
    });
    let mut rows = Rows {
        board,
        items,
        placed: Vec::with_capacity(ids.len()),
        budget,
    };
    if !rows.fill((1 << ids.len()) - 1, remaining, [0; 2]) {
        return None;
    }
    if transpose {
        for p in &mut rows.placed {
            let r = &mut p.rect;
            std::mem::swap(&mut r.x, &mut r.y);
            std::mem::swap(&mut r.right, &mut r.bottom);
        }
    }
    Some(rows.placed)
}

pub(in crate::packing) fn cheaper(
    problem: &Problem,
    row: &Layout,
    budget: &mut usize,
) -> Option<Layout> {
    let Goal::Film { meter, along_x } = &problem.goal else {
        return None;
    };
    if *budget == 0 || !(3..=MAX).contains(&row.placed.len()) {
        return None;
    }
    let g = problem.board.gap;
    let end = row
        .placed
        .iter()
        .map(|p| {
            if *along_x {
                p.rect.right
            } else {
                p.rect.bottom
            }
        })
        .max()?;
    let ids = row.placed.iter().map(|p| p.id).collect::<Vec<_>>();
    let used = row.placed.iter().map(|p| p.rect.area()).sum::<u64>();
    let credit = area(g, g).div_ceil(10_000) * 2147 * (ids.len() - 1) as u64;
    for limit in meter.lengths_before_marks() {
        let Some(span) = units(limit) else {
            continue;
        };
        if span == 0 || span + g >= end {
            continue;
        }
        let mut board = problem.board;
        if *along_x {
            board.w = span + g;
        } else {
            board.h = span + g;
        }
        if used > area(board.w, board.h) + credit {
            continue;
        }
        for transpose in [*along_x, !*along_x] {
            if let Some(placed) = fit(&problem.parts, &ids, board, transpose, budget) {
                return Some(Layout {
                    placed,
                    ends: vec![ids.len()],
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{models::Trim, packing::Score, vacuum::FilmMeter};

    // The large opposing pair leaves exactly 80 x 60 mm at the
    // corners. Either axis alone would need 100 mm clearance. The other
    // two pieces prevent moving a whole row onto a common edge.
    fn example(along_x: bool) -> (Problem<'static>, Layout) {
        let board = Board {
            w: 1_100_000,
            h: 2_900_000,
            gap: 100_000,
        };
        let mut parts = Vec::new();
        let mut row = Layout::default();
        for (id, (x, y, w, h)) in [
            (0, 0, 400, 490),
            (480, 551, 520, 250),
            (500, 0, 500, 450),
            (0, 590, 380, 210),
        ]
        .into_iter()
        .enumerate()
        {
            let (mut x, mut y) = (x * 1000, y * 1000);
            let (mut w, mut h) = (w * 1000 + board.gap, h * 1000 + board.gap);
            if along_x {
                std::mem::swap(&mut x, &mut y);
                std::mem::swap(&mut w, &mut h);
            }
            parts.push(Part {
                w,
                h,
                rotate: false,
            });
            row.placed.push(Placed {
                id,
                rect: Rect {
                    x,
                    y,
                    right: x + w,
                    bottom: y + h,
                },
                rotated: false,
            });
        }
        row.ends.push(parts.len());
        let trim = Trim {
            left: 0.,
            top: 0.,
            right: 0.,
            bottom: 0.,
        };
        let (w, h) = if along_x {
            (board.h, board.w)
        } else {
            (board.w, board.h)
        };
        let p = Problem {
            board: Board { w, h, ..board },
            parts,
            source: vec![],
            transpose: false,
            goal: Goal::Film {
                meter: FilmMeter::new(
                    (w - board.gap) as f64 / 1000.,
                    (h - board.gap) as f64 / 1000.,
                    trim,
                ),
                along_x,
            },
        };
        (p, row)
    }

    #[test]
    fn both_film_axes_can_reach_a_mark_with_diagonal_clearance() {
        for along_x in [false, true] {
            let (p, old) = example(along_x);
            assert!(cheaper(&p, &old, &mut 0).is_none());
            let mut budget = 24_000;
            let new = cheaper(&p, &old, &mut budget).unwrap();
            assert!(budget < 24_000);
            let mut scratch = Vec::new();
            assert_eq!(Score::measure(&p, &old, &mut scratch).marks, 1);
            assert_eq!(Score::measure(&p, &new, &mut scratch).marks, 0);
            let mut ids = Vec::new();
            let gap = p.board.gap;
            for a in &new.placed {
                let r = a.rect;
                assert!(!a.rotated);
                ids.push(a.id);
                assert_eq!((r.width(), r.height()), (p.parts[a.id].w, p.parts[a.id].h));
                assert!(r.right <= p.board.w && r.bottom <= p.board.h);
                for b in &new.placed {
                    if a.id == b.id {
                        continue;
                    }
                    let s = b.rect;
                    let dx = (r.x + gap)
                        .saturating_sub(s.right)
                        .max((s.x + gap).saturating_sub(r.right));
                    let dy = (r.y + gap)
                        .saturating_sub(s.bottom)
                        .max((s.y + gap).saturating_sub(r.bottom));
                    assert!(area(dx, dx) + area(dy, dy) >= area(gap, gap));
                }
            }
            ids.sort_unstable();
            assert_eq!(ids, [0, 1, 2, 3]);
            assert!(cheaper(&p, &new, &mut budget).is_none());
        }
    }

    #[test]
    fn opposing_pairs_need_the_full_gap_to_the_last_micron() {
        let (mut p, mut old) = example(false);
        let mut ids = [3, 1, 0, 2];
        for transpose in [true, false] {
            ids.rotate_left(1);
            let mut limit = Board {
                h: 900_000,
                ..p.board
            };
            assert!(fit(&p.parts, &ids, limit, transpose, &mut 24_000).is_some());
            limit.h -= 1;
            assert!(fit(&p.parts, &ids, limit, transpose, &mut 24_000).is_none());
        }
        let piece = &mut p.parts[0];
        std::mem::swap(&mut piece.w, &mut piece.h);
        piece.rotate = true;
        old.placed[0].rotated = true;
        let new = cheaper(&p, &old, &mut 24_000).unwrap();
        assert!(new.placed.iter().any(|a| a.id == 0 && a.rotated));
        p.goal = Goal::Feed { explicit: false };
        assert!(cheaper(&p, &old, &mut 24_000).is_none());
    }
}
