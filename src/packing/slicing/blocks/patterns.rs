//! Match edges without committing to a single decomposition of the order.
//! Keep alternative rectangular cutting trees for overlapping sets of
//! instances. Completed trees compete in a bounded exact-cover search.

use crate::packing::{area, Board, CutQuality, Goal, Layout, Placed, Problem, Rect};
use std::cmp::Reverse;
use std::collections::HashSet;

#[derive(Clone, Copy)]
struct Block {
    mask: u64,
    used: u64,
    w: u32,
    h: u32,
    children: [usize; 2],
    side_by_side: bool,
}

impl Block {
    fn edge(self, side_by_side: bool) -> u32 {
        if side_by_side {
            self.h
        } else {
            self.w
        }
    }

    fn emit(self, p: &Problem, pool: &[Self], x: u32, y: u32, out: &mut Layout) {
        if self.mask.is_power_of_two() {
            let id = self.mask.trailing_zeros() as usize;
            out.placed.push(Placed {
                id,
                rotated: p.parts[id].w != self.w,
                rect: Rect {
                    x,
                    y,
                    right: x + self.w,
                    bottom: y + self.h,
                },
            });
            return;
        }
        let [a, b] = self.children;
        pool[a].emit(p, pool, x, y, out);
        let (x, y) = if self.side_by_side {
            (x + pool[a].w, y)
        } else {
            (x, y + pool[a].h)
        };
        pool[b].emit(p, pool, x, y, out);
    }
}

// One bit per physical instance in a block, one bit per available
// load in its list of destinations. Loads are sorted shortest first.
#[derive(Default)]
struct Cover {
    by_part: Vec<Vec<(usize, u8)>>,
    seen: HashSet<(u64, u8)>,
    loads: u8,
}

impl Cover {
    fn register(&mut self, id: usize, mut mask: u64, fits: u8) {
        if fits == 0 || !self.seen.insert((mask, fits)) {
            return;
        }
        self.loads |= fits;
        while mask != 0 {
            self.by_part[mask.trailing_zeros() as usize].push((id, fits));
            mask &= mask - 1;
        }
    }

    // Branch on the part with the fewest registered trees. Try the
    // shortest eligible load for each tree to leave room for longer ones.
    fn choose(
        &self,
        left: u64,
        loads: u8,
        pool: &[Block],
        chosen: &mut Vec<usize>,
        budget: &mut usize,
    ) -> Option<bool> {
        if loads == 0 {
            return Some(left == 0);
        }
        if left == 0 {
            return Some(false);
        }
        let mut pending = left;
        let mut pivot = left.trailing_zeros() as usize;
        while pending != 0 {
            let part = pending.trailing_zeros() as usize;
            if self.by_part[part].len() < self.by_part[pivot].len() {
                pivot = part;
            }
            pending &= pending - 1;
        }
        for &(id, fits) in &self.by_part[pivot] {
            *budget = budget.checked_sub(1)?;
            let available = fits & loads;
            let mask = pool[id].mask;
            if available == 0 || mask & left != mask || loads.is_power_of_two() && mask != left {
                continue;
            }
            let shortest = available & available.wrapping_neg();
            chosen.push(id);
            if self.choose(left ^ mask, loads ^ shortest, pool, chosen, budget)? {
                return Some(true);
            }
            chosen.pop();
        }
        Some(false)
    }

    fn assemble(&self, p: &Problem, count: usize, pool: &[Block]) -> Option<Layout> {
        let loads = (1u8 << count) - 1;
        if self.loads != loads || self.by_part.iter().any(Vec::is_empty) {
            return None;
        }
        let mut chosen = Vec::with_capacity(count);
        if !self.choose(
            (1u64 << p.parts.len()) - 1,
            loads,
            pool,
            &mut chosen,
            &mut 25_000,
        )? {
            return None;
        }
        // The limits are tariff thresholds on identical physical stock.
        // Prefer fuller leading loads after assigning the thresholds.
        chosen.sort_by_key(|&id| Reverse(pool[id].used));
        let mut out = Layout::default();
        for id in chosen {
            pool[id].emit(p, pool, 0, 0, &mut out);
            out.ends.push(out.placed.len());
        }
        Some(out)
    }
}

#[derive(Clone, Copy)]
struct Limits {
    mismatch_per_mille: u64,
    keep: usize,
    parts: usize,
    max_waste_percent: u64,
    prefer_span: bool,
    pairs: usize,
}

struct Beam<'a> {
    boards: &'a [Board],
    largest: Board,
    waste: u64,
    limits: Limits,
    pairs_left: usize,
    seen: HashSet<(u64, u32, u32)>,
    next: Vec<(u64, Block)>,
}

impl Beam<'_> {
    fn fits(&self, block: Block, board: Board) -> bool {
        let cap = area(board.w, board.h);
        block.w <= board.w
            && block.h <= board.h
            && block.used + self.waste >= cap
            && (cap - block.used) * 100 <= cap * self.limits.max_waste_percent
    }

    fn offer(&mut self, pool: &[Block], left: usize, right: usize, side_by_side: bool) {
        let (a, b) = (pool[left], pool[right]);
        if a.mask & b.mask != 0 {
            return;
        }
        let (w, h) = if side_by_side {
            (a.w + b.w, a.h.max(b.h))
        } else {
            (a.w.max(b.w), a.h + b.h)
        };
        if w > self.largest.w || h > self.largest.h {
            return;
        }
        let mask = a.mask | b.mask;
        let used = a.used + b.used;
        let loss = area(w, h) - used;
        if loss > self.waste || !self.seen.insert((mask, w, h)) {
            return;
        }
        let block = Block {
            w,
            h,
            mask,
            used,
            children: [left, right],
            side_by_side,
        };
        // Keep complete loads first. Among partial trees rank by relative
        // internal waste, optionally favoring a long span by up to 2%.
        let rank = if self.boards.iter().any(|&b| self.fits(block, b)) {
            0
        } else {
            let mut rank = (loss as f64 * 100_000.0 / used as f64) as u64 + 3000;
            if self.limits.prefer_span {
                let x = u64::from(w) * 1000 / u64::from(self.largest.w);
                let y = u64::from(h) * 1000 / u64::from(self.largest.h);
                rank -= 2 * x.max(y);
            }
            rank
        };
        self.next.push((rank, block));
    }

    // Both lists are sorted by the touching edge. The start of the
    // allowable interval can only advance as the first edge grows.
    fn extend(&mut self, pool: &mut Vec<Block>, levels: &[[Vec<usize>; 2]]) {
        self.next.clear();
        self.seen.clear();
        let size = levels.len();
        let tolerance = self.limits.mismatch_per_mille;
        'pairs: for a in 1..=size / 2 {
            let b = size - a;
            for (axis, side_by_side) in [true, false].into_iter().enumerate() {
                let other = &levels[b][axis];
                let mut start = 0;
                for &left in &levels[a][axis] {
                    let edge = u64::from(pool[left].edge(side_by_side));
                    let low = (edge - edge * tolerance / 1000) as u32;
                    let high = (edge * 1000 / (1000 - tolerance)) as u32;
                    while start < other.len() && pool[other[start]].edge(side_by_side) < low {
                        start += 1;
                    }
                    for &right in &other[start..] {
                        if pool[right].edge(side_by_side) > high {
                            break;
                        }
                        if self.pairs_left == 0 {
                            break 'pairs;
                        }
                        self.pairs_left -= 1;
                        if a != b || left < right {
                            self.offer(pool, left, right, side_by_side);
                        }
                    }
                }
            }
        }
        if self.next.len() > self.limits.keep {
            self.next
                .select_nth_unstable_by_key(self.limits.keep, |&(rank, g)| {
                    (rank, g.mask, g.w, g.h)
                });
            self.next.truncate(self.limits.keep);
        }
        pool.extend(self.next.iter().map(|&(_, g)| g));
    }
}

fn search(p: &Problem, boards: &[Board], waste: u64, limits: Limits) -> Option<Layout> {
    let n = p.parts.len();
    if n > 63 || boards.len() > 7 || n > boards.len() * limits.parts {
        return None;
    }
    let largest = *boards.last()?;
    let mut pool = Vec::new();
    for (id, part) in p.parts.iter().enumerate() {
        for turn in [false, true] {
            if turn && (!part.rotate || part.w == part.h) {
                continue;
            }
            let (w, h) = if turn {
                (part.h, part.w)
            } else {
                (part.w, part.h)
            };
            if w <= largest.w && h <= largest.h {
                pool.push(Block {
                    mask: 1 << id,
                    used: area(w, h),
                    w,
                    h,
                    children: [0, 0],
                    side_by_side: false,
                });
            }
        }
    }
    let mut beam = Beam {
        boards,
        largest,
        waste,
        limits,
        pairs_left: limits.pairs,
        seen: HashSet::new(),
        next: Vec::new(),
    };
    let mut cover = Cover {
        by_part: vec![Vec::new(); n],
        ..Cover::default()
    };
    let mut levels = vec![Default::default()]; // index by number of parts
    let mut first = 0;
    for size in 1..=limits.parts {
        if crate::admission::cancelled() {
            return None;
        }
        let end = pool.len();
        for (i, &block) in pool.iter().enumerate().skip(first) {
            let mut fits = 0;
            for (j, &b) in boards.iter().enumerate() {
                if beam.fits(block, b) {
                    fits |= 1 << j;
                }
            }
            cover.register(i, block.mask, fits);
        }
        if let Some(layout) = cover.assemble(p, boards.len(), &pool) {
            return Some(layout);
        }
        if size == limits.parts || beam.pairs_left == 0 {
            break;
        }
        // An empty level is legal. Two smaller trees may still combine
        // to form the next level.
        levels.push([true, false].map(|side_by_side| {
            let mut ids = (first..end).collect::<Vec<_>>();
            ids.sort_unstable_by_key(|&i| (pool[i].edge(side_by_side), i));
            ids
        }));
        first = end;
        beam.extend(&mut pool, &levels);
    }
    None
}

pub(super) fn pack(
    p: &Problem,
    boards: &[Board],
    waste: u64,
    quality: CutQuality,
) -> Option<Layout> {
    if quality != CutQuality::Max {
        return search(
            p,
            boards,
            waste,
            Limits {
                mismatch_per_mille: 55,
                keep: 150,
                parts: 10,
                max_waste_percent: 12,
                prefer_span: false,
                pairs: 30_000,
            },
        );
    }
    // Sheet stock has one common extent. Reward wide or tall spans
    // and vary the edge tolerance before giving up on removing a sheet.
    if matches!(p.goal, Goal::Sheet { .. }) {
        return [38, 27, 48].into_iter().find_map(|mismatch_per_mille| {
            search(
                p,
                boards,
                waste,
                Limits {
                    mismatch_per_mille,
                    keep: 500,
                    parts: 12,
                    max_waste_percent: 14,
                    prefer_span: true,
                    pairs: 125_000,
                },
            )
        });
    }
    [
        Limits {
            mismatch_per_mille: 42,
            keep: 400,
            parts: 11,
            max_waste_percent: 12,
            prefer_span: false,
            pairs: 85_000,
        },
        Limits {
            mismatch_per_mille: 31,
            keep: 420,
            parts: 11,
            max_waste_percent: 11,
            prefer_span: false,
            pairs: 100_000,
        },
    ]
    .into_iter()
    .find_map(|limits| search(p, boards, waste, limits))
}
