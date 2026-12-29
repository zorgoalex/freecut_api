//! Recover small non-slicing sublayouts inside a dense free-form nest.
//! The sides of a ring obey four equalities in a perfect tiling.
//! With slack we use those relations to propose groups and then
//! price the actual area lost, including the holes between blocks.

use super::{area, extract, reconstruct, Assignment, Board, Forest, Group, Layout, Part};
use crate::packing::{Placed, Rect};

pub(super) const MAX_PARTS: usize = 96;
const TAIL: usize = 8;

/// A single orientation of a sublayout. Its envelope can be transposed
/// only if that operation is legal for every non-square leaf.
struct Block {
    envelope: Part,
    pieces: Vec<Placed>,
}

impl Block {
    fn leaf(id: usize, p: Part) -> Self {
        Block {
            // A square leaf stays unchanged under transposition. A square
            // composite may contain locked rectangles and must inherit
            // the rotation limits of all its children.
            envelope: Part {
                rotate: p.rotate || p.w == p.h,
                ..p
            },
            pieces: vec![Pose {
                id,
                w: p.w,
                h: p.h,
                turned: false,
            }
            .at(0, 0)],
        }
    }

    fn merge(blocks: &[Self], choice: &Merge) -> Self {
        let rotate = choice.parts.iter().all(|p| blocks[p.id].envelope.rotate);
        Self {
            envelope: Part {
                w: choice.width,
                h: choice.height,
                rotate,
            },
            pieces: restore(blocks, &choice.parts),
        }
    }
}

#[derive(Clone, Copy)]
struct Pose {
    id: usize,
    w: u32,
    h: u32,
    turned: bool,
}
impl Pose {
    fn at(self, x: u32, y: u32) -> Placed {
        Placed {
            id: self.id,
            rotated: self.turned,
            rect: Rect {
                x,
                y,
                right: x + self.w,
                bottom: y + self.h,
            },
        }
    }
    fn area(self) -> u64 {
        area(self.w, self.h)
    }
}

struct Merge {
    rank: f64,
    lost: u64,
    width: u32,
    height: u32,
    parts: Vec<Placed>,
}
impl Merge {
    fn offer(&mut self, rank: f64, lost: u64, width: u32, height: u32, parts: &[Placed]) {
        if rank < self.rank {
            self.rank = rank;
            self.lost = lost;
            self.width = width;
            self.height = height;
            self.parts.clear();
            self.parts.extend_from_slice(parts);
        }
    }
}

fn binary(poses: &[Pose], board: Board, slack: u64, best: &mut Merge) {
    for &a in poses {
        for &b in poses {
            if a.id <= b.id {
                continue;
            }
            for (w, h, p) in [
                (a.w + b.w, a.h.max(b.h), b.at(a.w, 0)),
                (a.w.max(b.w), a.h + b.h, b.at(0, a.h)),
            ] {
                if w > board.w || h > board.h {
                    continue;
                }
                let used = a.area() + b.area();
                let lost = area(w, h) - used;
                if lost > slack {
                    continue;
                }
                let edge = if p.rect.x > 0 {
                    a.h.abs_diff(b.h) as f64 / h as f64
                } else {
                    a.w.abs_diff(b.w) as f64 / w as f64
                };
                let coverage = used as f64 / area(board.w, board.h) as f64;
                let rank = edge + lost as f64 / used as f64 + coverage * 0.0001;
                best.offer(rank, lost, w, h, &[a.at(0, 0), p]);
            }
        }
    }
}

// Search a ring by choosing the centre e and the top left block a.
// In a tiling, a and e determine the height of b and width of d.
// Allow a small mismatch for nonzero slack. Test the actual envelope
// in both directions before charging the lost space (see diagram below).
fn rings(
    poses: &[Pose],
    board: Board,
    slack: u64,
    tol: u32,
    best: &mut Merge,
    budget: &mut usize,
) -> Option<()> {
    let mut xs = poses.to_vec();
    let mut ys = poses.to_vec();
    xs.sort_unstable_by_key(|p| p.w);
    ys.sort_unstable_by_key(|p| p.h);
    let delta = |v: u32| (v as u64 * tol as u64 / 1000) as u32;
    let near_w = |w: u32, d: u32| {
        let k = xs.partition_point(|p| p.w + d < w);
        xs[k..].iter().take_while(move |p| p.w <= w + d)
    };
    let near_h = |h: u32, d: u32| {
        let k = ys.partition_point(|p| p.h + d < h);
        ys[k..].iter().take_while(move |p| p.h <= h + d)
    };
    for &e in poses {
        for &a in poses {
            *budget = budget.checked_sub(1)?;
            if a.id == e.id || a.w <= e.w || a.h + e.h >= board.h {
                continue;
            }
            for &b in near_h(a.h + e.h, delta(a.h + e.h)) {
                *budget = budget.checked_sub(1)?;
                if b.id == a.id || b.id == e.id || a.w + b.w > board.w {
                    continue;
                }
                for &c in near_w(b.w + e.w, delta(b.w + e.w)) {
                    *budget = budget.checked_sub(1)?;
                    if c.id <= a.id
                        || c.id == b.id
                        || c.id == e.id
                        || c.h + b.h > board.h
                        || c.h + a.h + e.h > board.h
                    {
                        continue;
                    }
                    for &d in near_w(a.w - e.w, delta(a.w)) {
                        *budget = budget.checked_sub(1)?;
                        if d.id == a.id
                            || d.id == b.id
                            || d.id == c.id
                            || d.id == e.id
                            || d.h.abs_diff(c.h + e.h) > delta(c.h + e.h)
                        {
                            continue;
                        }
                        let left = a.w.max(d.w + e.w);
                        let top = b.h.max(a.h + e.h);
                        let w = (left + b.w).max(d.w + c.w);
                        let h = (top + c.h).max(a.h + d.h);
                        if w > board.w || h > board.h {
                            continue;
                        }
                        let used = a.area() + b.area() + c.area() + d.area() + e.area();
                        let lost = area(w, h) - used;
                        if lost > slack {
                            continue;
                        }
                        let edge = |p: u32, q: u32| p.abs_diff(q) as f64 / p.max(q) as f64;
                        let score = edge(a.w, d.w + e.w)
                            + edge(c.w, b.w + e.w)
                            + edge(b.h, a.h + e.h)
                            + edge(d.h, c.h + e.h);
                        let coverage = used as f64 / area(board.w, board.h) as f64;
                        // A ring has four simultaneous matches. Prefer
                        // a tight one to a merely close pair. On a
                        // perfect tiling take the first exact match,
                        // otherwise keep larger blocks available.
                        let rank = if lost == 0 {
                            -1.0 + coverage * 0.0001
                        } else {
                            0.005 * (score * 0.25 + lost as f64 / used as f64) + coverage * 0.0001
                        };
                        best.offer(
                            rank,
                            lost,
                            w,
                            h,
                            &[
                                a.at(0, 0),
                                b.at(left, 0),
                                d.at(0, a.h),
                                e.at(d.w, a.h),
                                c.at(d.w, top),
                            ],
                        );
                        if lost == 0 && tol == 0 {
                            return Some(());
                        }
                    }
                }
            }
        }
    }
    Some(())
}

// Expand a merged block in the requested orientation. Transposition
// swaps axes for every descendant, including the orientation flag of
// each non-square piece. All dimensions include the trailing gap.
fn restore(blocks: &[Block], placements: &[Placed]) -> Vec<Placed> {
    let mut expanded = Vec::new();
    for at in placements {
        debug_assert!(!at.rotated || blocks[at.id].envelope.rotate);
        for &piece in &blocks[at.id].pieces {
            let Rect {
                mut x,
                mut y,
                mut right,
                mut bottom,
            } = piece.rect;
            let mut rotated = piece.rotated;
            if at.rotated {
                std::mem::swap(&mut x, &mut y);
                std::mem::swap(&mut right, &mut bottom);
                if piece.rect.width() != piece.rect.height() {
                    rotated = !rotated;
                }
            }
            let r = at.rect;
            let rect = Rect {
                x: x + r.x,
                y: y + r.y,
                right: right + r.x,
                bottom: bottom + r.y,
            };
            expanded.push(Placed {
                id: piece.id,
                rotated,
                rect,
            });
        }
    }
    expanded
}

// Finish small groups using the slicing frontiers of all subsets.
// If the full set has no tree, reuse those same frontiers for a ring.
fn close(parts: &[Part], board: Board, slack: u64) -> Option<Layout> {
    let mut forest = Forest::new(parts, board, slack);
    let mut groups = parts
        .iter()
        .enumerate()
        .map(|(i, &p)| Group::new(p, i))
        .collect::<Vec<_>>();
    match forest.assign(false)? {
        Assignment::Impossible => None,
        Assignment::Sheets(top, _) => extract(&forest.table, &mut groups, top),
        Assignment::Frontiers(index) => surrounded(&forest, &index, &mut groups),
    }
}

pub(super) fn find(parts: &[Part], board: Board, mut left: u64) -> Option<Layout> {
    let capacity = area(board.w, board.h);
    debug_assert!((5..=MAX_PARTS).contains(&parts.len()) && left * 10 <= capacity);
    // Relative edge error in parts per thousand. Never relax the
    // dimension checks, even when the heuristic tolerance is nonzero.
    let tol = if left == 0 {
        0
    } else {
        (left * 1000 / capacity * 2).clamp(12, 115) as u32
    };
    let mut blocks = parts
        .iter()
        .enumerate()
        .map(|(id, &p)| Block::leaf(id, p))
        .collect::<Vec<_>>();
    let mut candidates = Vec::with_capacity(2 * parts.len());
    let mut best = Merge {
        rank: f64::INFINITY,
        lost: 0,
        width: 0,
        height: 0,
        parts: Vec::new(),
    };
    let mut budget = if left == 0 { 900_000 } else { 90_000 };
    while blocks.len() > 1 {
        if blocks.len() <= TAIL {
            let reduced = blocks.iter().map(|b| b.envelope).collect::<Vec<_>>();
            if let Some(done) = close(&reduced, board, left) {
                return Some(Layout {
                    placed: restore(&blocks, &done.placed),
                    ends: vec![parts.len()],
                });
            }
            if blocks.len() <= 5 {
                return None;
            }
        }
        best.rank = f64::INFINITY;
        candidates.clear();
        for (id, b) in blocks.iter().enumerate() {
            let p = b.envelope;
            if p.w <= board.w && p.h <= board.h {
                candidates.push(Pose {
                    id,
                    w: p.w,
                    h: p.h,
                    turned: false,
                });
            }
            if p.rotate && p.w != p.h && p.h <= board.w && p.w <= board.h {
                candidates.push(Pose {
                    id,
                    w: p.h,
                    h: p.w,
                    turned: true,
                });
            }
        }
        if blocks.len() >= 5 {
            rings(&candidates, board, left, tol, &mut best, &mut budget)?;
        }
        if !best.rank.is_finite() || best.lost > 0 {
            budget = budget.checked_sub(candidates.len() * candidates.len() / 2)?;
            binary(&candidates, board, left, &mut best);
        }
        if !best.rank.is_finite() {
            return None;
        }
        let merged = Block::merge(&blocks, &best);
        best.parts.sort_unstable_by_key(|r| std::cmp::Reverse(r.id));
        for p in &best.parts {
            blocks.swap_remove(p.id);
        }
        blocks.push(merged);
        left -= best.lost;
    }
    let final_block = blocks.pop()?;
    Some(Layout {
        placed: final_block.pieces,
        ends: vec![parts.len()],
    })
}

// Four corners surrounding a centre. Opposite corners a and c
// leave a horizontal strip for e. The other two corners b,d and e
// may use their narrowest available width within their height caps.
// Turning the whole arrangement through 180 degrees exchanges a,c
// without requiring any rotation of the parts inside a block.
//
//   a a a b       a.w + b.w <= W    a.h + d.h <= H
//   d e e b       c.w + d.w <= W    b.h + c.h <= H
//   d c c c       d.w + e.w + b.w <= W and a.h + e.h + c.h <= H
fn surrounded(forest: &Forest, index: &[usize], groups: &mut [Group]) -> Option<Layout> {
    let board = forest.board;
    let capacity = area(board.w, board.h);
    let all = index.len().checked_sub(1)?;
    let table = &forest.table;
    let entry = |mask: usize| &table[index[mask]].single;
    let narrow = |mask: usize, h: u32| {
        let v = entry(mask);
        if v.last()?.h > h {
            return None;
        }
        let i = v.partition_point(|s| s.h > h);
        v.get(i).map(|s| (i, *s))
    };
    let subsets = |mask: usize| {
        std::iter::successors(Some(mask), move |&m| m.checked_sub(1).map(|x| x & mask))
            .skip(1)
            .take_while(|&m| m != 0)
    };
    let mut budget = forest.budget.min(80_000);
    for a in subsets(all) {
        if entry(a).is_empty() || (all ^ a).count_ones() < 4 {
            continue;
        }
        for c in subsets(all ^ a).take_while(|&c| c > a) {
            let rest = all ^ a ^ c;
            if entry(c).is_empty() || rest.count_ones() < 3 {
                continue;
            }
            for (i, s) in entry(a).iter().enumerate() {
                for (j, t) in entry(c).iter().enumerate() {
                    budget = budget.checked_sub(1)?;
                    if s.h + t.h >= board.h {
                        continue;
                    }
                    // On the top s.h rows b must fill all the width
                    // left by a. On the bottom t.h rows d is paired
                    // with c. Unfillable widths consume our spare area.
                    let occupied = area(s.w, s.h) + area(t.w, t.h) + table[index[rest]].used;
                    let Some(spare) = capacity.checked_sub(occupied) else {
                        continue;
                    };
                    let band = board.h - s.h - t.h;
                    // b.w + d.w <= W - e.w, so across the two outer
                    // bands at least W + e.w - a.w - c.w is unused
                    // over the shorter height. The centre column has
                    // its own disjoint loss, including holes in e.
                    let lost = |width: u32| {
                        area((board.w + width).saturating_sub(s.w + t.w), s.h.min(t.h))
                    };
                    if lost(1) > spare {
                        continue;
                    }
                    for e in subsets(rest) {
                        let Some((k, u)) = narrow(e, band) else {
                            continue;
                        };
                        if lost(u.w) + area(band, u.w) > spare + table[index[e]].used {
                            continue;
                        }
                        for b in subsets(rest ^ e) {
                            budget = budget.checked_sub(1)?;
                            let Some((p, v)) = narrow(b, board.h - t.h) else {
                                continue;
                            };
                            if s.w + v.w > board.w || u.w + v.w >= board.w {
                                continue;
                            }
                            let d = rest ^ e ^ b;
                            let Some((q, w)) = narrow(d, board.h - s.h) else {
                                continue;
                            };
                            if w.w + t.w > board.w || w.w + u.w + v.w > board.w {
                                continue;
                            }
                            let mut layout = Layout::default();

                            for (mask, shape, x, y) in [
                                (a, i, 0, 0),
                                (b, p, s.w.max(w.w + u.w), 0),
                                (d, q, 0, s.h),
                                (e, k, w.w, s.h),
                                (c, j, w.w, v.h.max(s.h + u.h)),
                            ] {
                                reconstruct(table, groups, (index[mask], shape), x, y, &mut layout);
                            }
                            layout.ends.push(layout.placed.len());
                            return Some(layout);
                        }
                    }
                }
            }
        }
    }
    None
}

#[test]
fn square_composites_inherit_rotation_locks() {
    // Two locked strips make a square, then the square joins a
    // rotatable leaf. Transposition must remain forbidden.
    let strip = Part {
        w: 80,
        h: 40,
        rotate: false,
    };
    let blocks = [Block::leaf(0, strip), Block::leaf(1, strip)];
    let at = |id, y, h| {
        Pose {
            id,
            w: 80,
            h,
            turned: false,
        }
        .at(0, y)
    };
    let mut group = Merge {
        rank: 0.0,
        lost: 0,
        width: 80,
        height: 80,
        parts: vec![at(0, 0, 40), at(1, 40, 40)],
    };
    let square = Block::merge(&blocks, &group);
    assert!(!square.envelope.rotate);
    group.height = 120;
    group.parts = vec![at(0, 0, 80), at(1, 80, 40)];
    let leaf = Block::leaf(
        2,
        Part {
            rotate: true,
            ..strip
        },
    );
    let parent = Block::merge(&[square, leaf], &group);
    assert!(!parent.envelope.rotate);
    let leaf = Block::leaf(
        2,
        Part {
            rotate: true,
            ..strip
        },
    );
    let square = Block::leaf(0, Part { h: 80, ..strip });
    let parent = Block::merge(&[square, leaf], &group);
    assert!(parent.envelope.rotate);
    let pos = Pose {
        id: 0,
        w: 120,
        h: 80,
        turned: true,
    };
    let placed = restore(&[parent], &[pos.at(3, 10)]);
    assert!(!placed[0].rotated);
    assert!(placed[1].rotated);
    assert_eq!((placed[1].rect.x, placed[1].rect.bottom), (83, 90));
}
