//! On a full sheet the left end of every locally lowest contour step
//! must be occupied. Branch there, favoring the most constrained step.
//! A small subset-sum table rules out gaps that cannot be tiled.

use super::{
    area, predecessors, through_cuts, Board, Branch, CutQuality, Layout, Orientations, Part,
    Placed, Problem, Rect, State, Step, EMPTY,
};
use std::cmp::Reverse;

struct Tile<'a> {
    board: Board,
    parts: &'a [Part],
    target: usize,
    unit: u32,
    sides: Vec<(u32, u32)>,
    turns: Orientations,
    next: [u128; 128],
    slicing: bool,
    scratch: Vec<Rect>,
    budget: usize,
    long_first: bool,
}

struct Valley {
    x: u32,
    y: u32,
    span: u32,
    edges: [u32; 2],
    moves: [u128; 2],
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

// Bit k certifies a sum of k units. Sums outside this small table
// remain possible. Widths and heights are independent relaxations.
fn possible(sums: u128, length: u32) -> bool {
    length >= 128 || (sums >> length) & 1 == 1
}

impl Tile<'_> {
    fn spans(&self, mut pending: u128) -> (u32, u128, u128) {
        let mut smallest = u32::MAX;
        let (mut horizontal, mut vertical) = (1u128, 1u128);
        while pending != 0 {
            let id = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            let (w, h) = self.sides[id];
            smallest = smallest.min(w.min(h));
            let mut dx = horizontal.checked_shl(w).unwrap_or_default();
            let mut dy = vertical.checked_shl(h).unwrap_or_default();
            if self.parts[id].rotate {
                dx |= horizontal.checked_shl(h).unwrap_or_default();
                dy |= vertical.checked_shl(w).unwrap_or_default();
            }
            horizontal |= dx;
            vertical |= dy;
        }
        (smallest, horizontal, vertical)
    }

    fn valley(
        &mut self,
        steps: &[Step],
        ready: u128,
        smallest: u32,
        horizontal: u128,
        vertical: u128,
    ) -> Option<Valley> {
        let board = self.board;
        let mut best = None;
        let mut least = u32::MAX;
        for (i, &Step { start, depth }) in steps.iter().enumerate() {
            let dy = (board.h - depth) / self.unit;
            if !possible(vertical, dy) {
                return None;
            }
            let left = if i == 0 { board.h } else { steps[i - 1].depth };
            let Step {
                start: end,
                depth: right,
            } = steps.get(i + 1).copied().unwrap_or(Step {
                start: board.w,
                depth: board.h,
            });
            if depth >= left.min(right) {
                continue;
            }
            let dx = (end - start) / self.unit;
            if !possible(horizontal, dx) {
                return None;
            }
            self.budget = self.budget.saturating_sub(ready.count_ones() as usize);
            if self.budget == 0 {
                return None;
            }
            let fits = |span, length, sums| {
                length <= span
                    && (length == span
                        || (span - length >= smallest && possible(sums, span - length)))
            };
            let mut moves = [0; 2];
            for (rot, options) in [self.turns.normal, self.turns.turned]
                .into_iter()
                .enumerate()
            {
                let mut mask = options & ready;
                while mask != 0 {
                    let id = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    let (a, b) = self.sides[id];
                    let (w, h) = if rot == 1 { (b, a) } else { (a, b) };
                    if fits(dx, w, horizontal) && fits(dy, h, vertical) {
                        moves[rot] |= 1u128 << id;
                    }
                }
            }
            let count = moves[0].count_ones() + moves[1].count_ones();
            if count == 0 {
                return None;
            }
            if count < least {
                least = count;
                best = Some(Valley {
                    x: start,
                    y: depth,
                    span: end - start,
                    edges: [left, right],
                    moves,
                });
            }
        }
        best
    }

    fn fill(&mut self, parent: &State, stack: &mut [State]) -> Option<Layout> {
        let board = self.board;
        let full = |s: &State| s.skyline.len() == 1 && s.skyline[0].depth == board.h;
        let (child, later) = stack.split_first_mut()?;
        let open = full(parent);
        let steps = if open { &EMPTY[..] } else { &parent.skyline };
        let (smallest, horizontal, vertical) = self.spans(parent.pending);
        let Valley {
            x,
            y,
            span,
            edges,
            moves,
        } = self.valley(steps, parent.ready, smallest, horizontal, vertical)?;
        let mut branches = Vec::new();
        for (rotated, mut mask) in [(false, moves[0]), (true, moves[1])] {
            while mask != 0 {
                let id = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let p = self.parts[id];
                let (w, h) = if rotated { (p.h, p.w) } else { (p.w, p.h) };
                let rect = Rect {
                    x,
                    y,
                    right: x + w,
                    bottom: y + h,
                };
                let flush = u32::from(span == w) * 2
                    + u32::from(edges[0] == rect.bottom)
                    + u32::from(edges[1] == rect.bottom);
                // Across several sheets prefer shapes that can be raised
                // flush with either neighbor using the remaining lengths.
                let support = if self.target > 1 {
                    [edges[0], edges[1], board.h]
                        .into_iter()
                        .filter(|&edge| {
                            edge > rect.bottom
                                && possible(vertical, (edge - rect.bottom) / self.unit)
                        })
                        .count() as u32
                } else {
                    0
                };
                let size = if self.long_first {
                    u64::from(w.max(h))
                } else {
                    area(w, h)
                };
                branches.push((flush * 4 + support, size, Placed { id, rotated, rect }));
            }
        }
        branches.sort_unstable_by_key(|&(matches, size, p)| {
            (Reverse(matches), Reverse(size), p.id, p.rotated)
        });
        for (_, _, piece) in branches {
            if self.budget == 0 {
                break;
            }
            child.place(
                parent,
                Branch {
                    id: piece.id as u16,
                    rect: piece.rect,
                    rotated: piece.rotated,
                    open,
                    lost: 0,
                    cost: 0,
                    parent: 0,
                },
                board,
            );
            child.ready = (parent.ready & child.pending) | self.next[piece.id];
            if full(child) && self.slicing {
                let start = child.layout.ends.last().copied().unwrap_or(0);
                self.scratch.clear();
                self.scratch
                    .extend(child.layout.placed[start..].iter().map(|p| p.rect));
                if !through_cuts(&mut self.scratch, &|r, h| {
                    if h {
                        (r.y, r.bottom)
                    } else {
                        (r.x, r.right)
                    }
                }) {
                    continue;
                }
            }
            if child.pending == 0 {
                if full(child) && child.layout.ends.len() + 1 == self.target {
                    child.layout.ends.push(self.parts.len());
                    return Some(std::mem::take(&mut child.layout));
                }
            } else if let Some(result) = self.fill(child, later) {
                return Some(result);
            }
        }
        None
    }
}

pub(in crate::packing) fn tile(
    problem: &Problem,
    target: usize,
    quality: CutQuality,
) -> Option<Layout> {
    let n = problem.parts.len();
    let board = problem.board;
    if !(4..=128).contains(&n)
        || !(1..=4).contains(&target)
        || problem.parts.iter().map(|p| area(p.w, p.h)).sum::<u64>()
            != area(board.w, board.h) * target as u64
    {
        return None;
    }
    let unit = problem
        .parts
        .iter()
        .fold(gcd(board.w, board.h), |g, p| gcd(gcd(g, p.w), p.h));
    let mut root = State {
        skyline: EMPTY.to_vec(),
        pending: u128::MAX >> (128 - n),
        ..State::default()
    };
    let mut solver = Tile {
        board,
        target,
        unit,
        sides: problem
            .parts
            .iter()
            .map(|p| (p.w / unit, p.h / unit))
            .collect(),
        parts: &problem.parts,
        turns: Orientations::new(&problem.parts, board),
        next: [0; 128],
        slicing: problem.slicing(),
        scratch: Vec::new(),
        budget: 0,
        long_first: false,
    };
    for (i, prior) in predecessors(&problem.parts).into_iter().enumerate() {
        if prior == 0 {
            root.ready |= 1u128 << i;
        } else {
            solver.next[prior.trailing_zeros() as usize] = 1u128 << i;
        }
    }
    let mut stack = vec![State::default(); n];
    for long_first in [false, true] {
        solver.budget = match quality {
            CutQuality::Fast if target == 1 && solver.slicing => 8_000,
            CutQuality::Fast => 24_000,
            CutQuality::Balanced => 90_000,
            CutQuality::Max => 440_000,
        };
        solver.long_first = long_first;
        if let Some(complete) = solver.fill(&root, &mut stack) {
            return Some(complete);
        }
    }
    None
}
