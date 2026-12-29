//! For dense orders with a handful of parts per sheet, enumerate
//! promising single-sheet patterns, then cover the required counts.
//! The pool and both searches are bounded. Failure has no implications
//! for feasibility and leaves the existing layout intact.

use super::{area, Board, Branch, Layout, Part, Placed, Rect, State, EMPTY};
use std::cmp::Reverse;
use std::collections::HashSet;

const DEPTH: usize = 7;
const MAX_PATTERNS: usize = 2_048;

struct Kind {
    part: Part,
    members: Vec<usize>,
    unit: u128,
    mask: u128,
}
#[derive(Clone, Copy)]
struct Choice {
    id: usize,
    rotated: bool,
    w: u32,
    h: u32,
}

struct Pattern {
    key: u128,
    used: u64,
    pieces: Vec<Placed>,
}

struct Generator<'a> {
    board: Board,
    kinds: &'a [Kind],
    choices: Vec<Choice>,
    widths: super::SideIndex,
    spans: super::SideIndex,
    heights: Vec<(u32, u32, u64)>,
    mean: u64,
    seen: HashSet<u128>,
    patterns: Vec<Pattern>,
    budget: usize,
}

impl Generator<'_> {
    fn threshold(&self, capacity: u64, depth: usize) -> u64 {
        // Short patterns can leave more free space. For longer ones
        // stay within one percentage point of the required mean fill.
        self.mean - capacity / if depth <= 4 { 20 } else { 100 }
    }

    fn record(&mut self, key: u128, used: u64, row: &[Placed], last: Option<Placed>) {
        if self.seen.insert(key) {
            let mut pieces = Vec::with_capacity(row.len() + usize::from(last.is_some()));
            pieces.extend_from_slice(row);
            pieces.extend(last);
            self.patterns.push(Pattern { key, used, pieces });
        }
    }

    fn generate(&mut self, node: &State, stack: &mut [State], key: u128, max_part: u64) {
        let board = self.board;
        let capacity = area(board.w, board.h);
        let depth = node.layout.placed.len();
        let threshold = self.threshold(capacity, depth);
        if node.used >= threshold {
            self.record(key, node.used, &node.layout.placed, None);
            if self.patterns.len() >= MAX_PATTERNS {
                return;
            }
        }
        let Some((child, levels)) = stack.split_first_mut() else {
            return;
        };
        let band = &node.skyline;
        // A pattern always grows from the leftmost lowest step.
        let Some(i) = (0..band.len()).min_by_key(|&j| band[j].depth) else {
            return;
        };
        let low = band[i].depth;
        let x = band[i].start;
        let left = if i == 0 { u32::MAX } else { band[i - 1].depth };
        let end = band[i..]
            .iter()
            .find(|s| s.depth >= left)
            .map_or(board.w, |s| s.start);
        let Some(&(_, _, big)) = self.heights.iter().rev().find(|p| p.0 <= board.h - low) else {
            return;
        };
        let reach = big.min(max_part) * levels.len() as u64;
        if node.used + reach + big.min(max_part) < threshold {
            return;
        }
        self.budget = self.budget.saturating_sub(self.choices.len());
        if self.budget == 0 {
            return;
        }
        // Preserve the probe count and order of a full scan.
        // Each orientation has its own bit in both indices.
        let mut candidates = self.widths.through(end - x) & self.spans.through(board.h - low);
        while candidates != 0 {
            let k = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            let Choice { id, rotated, w, h } = self.choices[k];
            let right = x + w;
            let size = area(w, h);
            // Kinds are ordered by decreasing area. Even the
            // largest possible completion cannot use the suffix.
            if (depth == 0 && size * 4 < capacity) || node.used + size + reach < threshold {
                break;
            }
            if right > end || low + h > board.h || size > max_part {
                continue;
            }
            let kind = &self.kinds[id];
            if key & kind.mask == kind.unit * kind.members.len() as u128 {
                continue;
            }
            let mut y = low;
            let mut under = 0;
            for j in i..band.len() {
                let step = band[j];
                if step.start >= right {
                    break;
                }
                y = y.max(step.depth);
                let stop = band.get(j + 1).map_or(board.w, |s| s.start);
                under += area(stop.min(right) - step.start, step.depth);
            }
            // The first tier starts with tall parts. Above it favor
            // near-complete columns, especially for narrow fillers.
            let base = if y == 0 { 4 } else { 7 };
            let minimum = if w * 4 < board.w { base + 2 } else { base };
            if y + h > board.h || (y + h) * 10 < minimum * board.h {
                continue;
            }
            let lost = node.lost + area(w, y) - under;
            if lost > capacity - threshold {
                continue;
            }
            let rect = Rect {
                x,
                y,
                right,
                bottom: y + h,
            };
            let piece = Placed { id, rotated, rect };
            if levels.is_empty() {
                // There is no next placement. Raising valleys could
                // discard at most capacity - used, so skip the copy
                // and update of the skyline for this final rectangle.
                let used = node.used + size;
                if used >= self.threshold(capacity, depth + 1) {
                    self.record(key + kind.unit, used, &node.layout.placed, Some(piece));
                    if self.patterns.len() >= MAX_PATTERNS {
                        return;
                    }
                }
                continue;
            }
            let branch = Branch {
                id: piece.id as u16,
                rect: piece.rect,
                rotated: piece.rotated,
                lost,
                open: false,
                parent: 0,
                cost: 0,
            };
            child.place(node, branch, board);
            if !child.raise_valleys(board, capacity - threshold, |w, h| {
                self.heights
                    .iter()
                    .take_while(|v| v.0 <= h)
                    .any(|p| p.1 <= w)
            }) {
                continue;
            }
            self.generate(
                child,
                levels,
                key + kind.unit,
                if depth == 0 { size } else { max_part },
            );
            if self.budget == 0 || self.patterns.len() >= MAX_PATTERNS {
                return;
            }
        }
    }
}

struct Cover<'a> {
    kinds: &'a [Kind],
    patterns: Vec<Pattern>,
    by_kind: Vec<Vec<usize>>,
    flags: u128,
    failed: HashSet<(u128, usize)>,
    solution: Vec<usize>,
    budget: usize,
}

impl Cover<'_> {
    fn choose(&mut self, pending: u128, left: usize) -> bool {
        if pending == 0 || left == 0 {
            return pending == 0;
        }
        if self.failed.len() >= 8192 || !self.failed.insert((pending, left)) {
            return false;
        }
        // Choose a scarce kind first. Weight the number of patterns
        // by the outstanding quantity, preserving area order on ties.
        let mut rare = None;
        let mut cost = usize::MAX;
        for (i, k) in self.kinds.iter().enumerate() {
            let count = ((pending & k.mask) >> k.unit.trailing_zeros()) as usize;
            if count == 0 {
                continue;
            }
            let c = (self.by_kind[i].len() << 16) / (count * 4 + 1);
            if c < cost {
                cost = c;
                rare = Some(i);
            }
        }
        let Some(pivot) = rare else {
            return false;
        };
        for j in 0..self.by_kind[pivot].len() {
            if self.budget == 0 {
                return false;
            }
            self.budget -= 1;
            let id = self.by_kind[pivot][j];
            let key = self.patterns[id].key;
            // Each count has a guard bit. All survive a subtraction
            // exactly when no pattern count exceeds available demand.
            if ((pending | self.flags) - key) & self.flags != self.flags
                || (left == 1 && pending != key)
            {
                continue;
            }
            if self.choose(pending - key, left - 1) {
                self.solution.push(id);
                return true;
            }
        }
        false
    }
}

pub(in crate::packing) fn cover(problem: &super::Problem, target: usize) -> Option<Layout> {
    let n = problem.parts.len();
    if problem.slicing()
        || !(5..=12).contains(&target)
        || !(24..=64).contains(&n)
        || n > DEPTH * target
    {
        return None;
    }
    let board = problem.board;
    if board.w <= board.h {
        return find(&problem.parts, board, target);
    }
    let mut layout = find(
        &super::transpose_parts(&problem.parts),
        super::orient(board, true),
        target,
    )?;
    super::restore_axes(&mut layout, true);
    Some(layout)
}

fn find(parts: &[Part], board: Board, target: usize) -> Option<Layout> {
    let capacity = area(board.w, board.h);
    let total = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let mean = total / target as u64;
    if mean * 10 < capacity * 9
        || total > capacity * target as u64
        || parts
            .iter()
            .filter(|p| area(p.w, p.h) * 4 >= capacity)
            .count()
            < target
    {
        return None;
    }
    // Each pattern starts with its largest piece occupying at least
    // a quarter of a board. Store group indices until a cover succeeds.
    let mut kinds: Vec<Kind> = Vec::new();
    for (id, &part) in parts.iter().enumerate() {
        if let Some(k) = kinds
            .iter_mut()
            .find(|k| k.part.w == part.w && k.part.h == part.h && k.part.rotate == part.rotate)
        {
            k.members.push(id);
        } else {
            kinds.push(Kind {
                part,
                members: vec![id],
                unit: 0,
                mask: 0,
            });
        }
    }
    if kinds.len() > 32 {
        return None;
    }
    kinds.sort_by_key(|g| Reverse(area(g.part.w, g.part.h)));
    let (mut full, mut flags, mut shift) = (0, 0, 0);
    let mut choices = Vec::new();
    for (id, k) in kinds.iter_mut().enumerate() {
        // ceil(log2(q+1))+1 bits per quantity q, at most 2*q bits.
        let q = k.members.len() as u128;
        k.unit = 1u128 << shift;
        shift += q.ilog2() + 1;
        k.mask = (1u128 << shift) - k.unit;
        flags |= 1u128 << shift;
        shift += 1;
        full |= q * k.unit;
        let p = k.part;
        for rotated in [false, true] {
            if rotated && (!p.rotate || p.w == p.h) {
                continue;
            }
            let (w, h) = if rotated { (p.h, p.w) } else { (p.w, p.h) };
            if w <= board.w && h <= board.h {
                choices.push(Choice { id, rotated, w, h });
            }
        }
    }
    // A height breakpoint records the narrowest and the largest
    // eligible piece. Ignoring used copies only relaxes these tests.
    let mut heights = choices
        .iter()
        .map(|p| (p.h, p.w, area(p.w, p.h)))
        .collect::<Vec<_>>();
    heights.sort_unstable();
    let mut prev = (0, u32::MAX, 0);
    heights.retain_mut(|p| {
        if p.1 >= prev.1 && p.2 <= prev.2 {
            return false;
        }
        p.1 = p.1.min(prev.1);
        p.2 = p.2.max(prev.2);
        prev = *p;
        true
    });
    let mut generator = Generator {
        board,
        kinds: &kinds,
        widths: super::SideIndex::new(&choices, board.w, |v| v.w),
        spans: super::SideIndex::new(&choices, board.h, |v| v.h),
        choices,
        heights,
        mean,
        seen: HashSet::new(),
        patterns: Vec::new(),
        budget: 450_000,
    };
    let root = State {
        skyline: EMPTY.to_vec(),
        ..State::default()
    };
    generator.generate(&root, &mut vec![State::default(); DEPTH], 0, capacity);
    let mut patterns = generator.patterns;
    patterns.sort_unstable_by_key(|p| (Reverse(p.used), p.key));
    let mut by_kind = vec![Vec::new(); kinds.len()];
    for (i, k) in kinds.iter().enumerate() {
        for (j, p) in patterns.iter().enumerate() {
            if p.key & k.mask != 0 {
                by_kind[i].push(j);
            }
        }
    }
    let mut cover = Cover {
        kinds: &kinds,
        patterns,
        by_kind,
        flags,
        failed: HashSet::new(),
        solution: Vec::new(),
        budget: 150_000,
    };
    if !cover.choose(full, target) {
        return None;
    }
    let mut layout = Layout::default();
    let mut counts = vec![0; kinds.len()];
    for i in cover.solution {
        for p in &cover.patterns[i].pieces {
            let count = &mut counts[p.id];
            let id = *kinds[p.id].members.get(*count)?;
            *count += 1;
            layout.placed.push(Placed { id, ..*p });
        }
        layout.ends.push(layout.placed.len());
    }
    (layout.placed.len() == parts.len()).then_some(layout)
}
