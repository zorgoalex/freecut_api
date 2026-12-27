//! Bounded beam search on the exposed contour of one sheet at a time.
//! A branch may place any remaining shape in either legal orientation.
//! Space covered by the contour is never reopened, so the waste below it
//! is a lower bound for all descendants of the branch.

use super::{
    area, geometry::through_cuts, Board, CutQuality, Goal, Layout, Part, Placed, Problem, Rect,
};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Step {
    start: u32,
    depth: u32,
}

const EMPTY: [Step; 1] = [Step { start: 0, depth: 0 }];

#[derive(Clone, Default)]
struct State {
    layout: Layout,
    skyline: Vec<Step>,
    pending: u128,
    // First unplaced copy of each interchangeable shape.
    ready: u128,
    lost: u64,
    used: u64,
    bottom: u32,
    last_top: u32,
}

#[derive(Clone, Copy)]
struct Branch {
    cost: i64,
    // Keep the many candidates sorted at each depth compact. Only
    // selected branches become full Placed values. The beam width is
    // checked in resume, and each part is identified by a bit in u128.
    parent: u16,
    id: u16,
    rect: Rect,
    rotated: bool,
    lost: u64,
    open: bool,
}

#[derive(Clone, Copy)]
enum Guide {
    Density,
    Coverage,
    Compact,
    Fill,
    Waste,
    Shelf,
    Edge,
    Tight,
    Balanced,
    Contact,
}

impl Guide {
    // At a fixed depth every node has the same number of pieces. Balance
    // packing large parts early against leaving gaps behind the frontier.
    // Ratios are normalized by covered area or by one sheet. For this
    // search at most 64 sheets of 10^16 square units are accumulated.
    fn score(self, used: u64, sheet: u64, lost: u64, trapped: u64, below: u64, slack: u64) -> i64 {
        let ratio = |a: u64, b: u64| (a as f64 / b as f64 * 1.0e12) as i64;
        match self {
            Self::Contact => (8 * (lost + trapped)) as i64 - (4 * used) as i64,
            Self::Balanced => (8 * (lost + trapped) + slack / 2) as i64 - (used * 2) as i64,
            Self::Density => ratio(lost + below + trapped, used),
            Self::Coverage => ratio(lost + below, used) - ratio(used, 10 * sheet),
            Self::Compact => ratio(lost + below / 2 + trapped, used) - ratio(used, 10 * sheet),
            Self::Fill => ratio(lost + below + trapped, used) - ratio(used, 4 * sheet),
            Self::Waste => ratio(2 * lost + below + trapped, used) - ratio(used, 3 * sheet),
            Self::Shelf => (6 * (lost + trapped) + slack / 20) as i64 - used as i64,
            // Near capacity, trade a little early coverage for fewer narrow gaps.
            Self::Tight => (5 * (lost + trapped) + below / 4) as i64 - (used / 4) as i64,
            Self::Edge => (4 * (lost + trapped) + below) as i64 - used as i64,
        }
    }
}

// Extra guides close narrow valleys where no remaining part can land.
// They may also require the next move to start at or bridge the lowest step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Any,
    CloseGaps,
    SpanLowest,
    StartLowest,
}

#[derive(Clone, Copy)]
struct Remainder {
    width: usize,
    guide: Guide,
    focus: Focus,
}

struct Beam<'a> {
    board: Board,
    pages: Vec<(Board, u64)>,
    parts: &'a [Part],
    predecessor: Vec<u128>,
    guide: Guide,
    target: usize,
    slack: u64,
    focus: Focus,
}

// Coarse index of physical side lengths. Each prefix mask contains
// every part in the current size band and all smaller bands. A query
// keeps both boundary bands in full, so it can include false positives
// but never excludes a fitting side. Exact dimensions are tested below.
// Each bit is the original ID, including copies not yet unlocked.
struct SideIndex {
    shift: u32,
    fits: [u128; 33],
}
impl SideIndex {
    fn new<T>(parts: &[T], extent: u32, side: impl Fn(&T) -> u32) -> Self {
        let shift = (32 - extent.leading_zeros()).saturating_sub(5);
        let mut fits = [0u128; 33];
        for (i, p) in parts.iter().enumerate() {
            let v = side(p);
            if v <= extent {
                fits[(v >> shift) as usize + 1] |= 1u128 << i;
            }
        }
        let mut ready = 0;
        for v in fits.iter_mut().skip(1) {
            ready |= *v;
            *v = ready;
        }
        Self { shift, fits }
    }
    #[inline]
    fn through(&self, v: u32) -> u128 {
        self.fits[(v >> self.shift) as usize + 1]
    }
    #[inline]
    fn range(&self, lo: u32, hi: u32) -> u128 {
        self.through(hi) & !self.fits[(lo >> self.shift) as usize]
    }
}

/// Valid orientations depend only on the sheet size. A move consumes
/// exactly the same probe budget as a scan of all active representatives.
struct Orientations {
    x: SideIndex,
    y: SideIndex,
    normal: u128,
    turned: u128,
    min_side: u32,
    shortest_parts: u128,
}

impl Orientations {
    fn new(parts: &[Part], board: Board) -> Self {
        let (mut normal, mut turned) = (0, 0);
        let mut min_side = u32::MAX;
        let mut shortest_parts = 0;
        for (i, p) in parts.iter().enumerate() {
            let side = p.w.min(p.h);
            if side < min_side {
                min_side = side;
                shortest_parts = 0;
            }
            if side == min_side {
                shortest_parts |= 1u128 << i;
            }
            if p.w <= board.w && p.h <= board.h {
                normal |= 1u128 << i;
            }
            if p.rotate && p.w != p.h && p.h <= board.w && p.w <= board.h {
                turned |= 1u128 << i;
            }
        }
        Self {
            x: SideIndex::new(parts, board.w.max(board.h), |p| p.w),
            y: SideIndex::new(parts, board.w.max(board.h), |p| p.h),
            normal,
            turned,
            min_side,
            shortest_parts,
        }
    }

    fn shortest(&self, parts: &[Part], mut ready: u128) -> u32 {
        // Most expansions still have a copy of the globally shortest
        // side available. Only scan the mask after the last such copy.
        if ready & self.shortest_parts != 0 {
            return self.min_side;
        }
        let mut side = u32::MAX;
        while ready != 0 {
            let p = parts[ready.trailing_zeros() as usize];
            ready &= ready - 1;
            side = side.min(p.w.min(p.h));
        }
        side
    }
}
// Consecutive trials share only storage. Reset the live root and
// overwrite each selected child's geometry before reading it.
#[derive(Default)]
struct Workspace {
    first: Vec<State>,
    second: Vec<State>,
    moves: Vec<Branch>,
    cuts: Vec<Rect>,
}
impl Workspace {
    fn reset(&mut self, width: usize) {
        if self.first.len() < width {
            self.first.resize_with(width, State::default);
            self.second.resize_with(width, State::default);
        }
        self.first[0] = State::default();
    }
}
impl Beam<'_> {
    fn page(&self, index: usize) -> (Board, u64) {
        self.pages
            .get(index)
            .copied()
            .unwrap_or_else(|| (self.board, area(self.board.w, self.board.h) * index as u64))
    }

    fn expand(
        &self,
        parent: usize,
        node: &State,
        open: bool,
        options: &[Orientations],
        out: &mut Vec<Branch>,
        budget: &mut usize,
    ) {
        let page = node.layout.ends.len() + usize::from(open);
        let (board, closed) = self.page(page);
        let band = if open { &EMPTY[..] } else { &node.skyline };
        let sheet = area(board.w, board.h);
        let waste = if open { closed - node.used } else { node.lost };
        if waste > self.slack {
            return;
        }

        let lowest = if matches!(self.focus, Focus::Any | Focus::CloseGaps) {
            0
        } else {
            band.iter().map(|q| q.depth).min().unwrap_or(0)
        };
        // Every orientation is charged for all contour steps, including
        // those rejected by the alignment rules. A completed expansion
        // is sorted by the full branch key, independently of visit order.
        let moves = &options[if self.pages.is_empty() { 0 } else { page }];
        let normal = node.ready & moves.normal;
        let turned = node.ready & moves.turned;
        let total = (normal.count_ones() + turned.count_ones()) as usize;
        let shortest = moves.shortest(self.parts, node.ready);
        *budget = budget.saturating_sub(total * band.len());
        if *budget == 0 {
            return;
        }
        let base_top = if open { 0 } else { node.last_top };
        let below_at = |top: u32| -> u64 {
            band.iter()
                .enumerate()
                .map(|(i, s)| {
                    let end = band.get(i + 1).map_or(board.w, |v| v.start);
                    area(end - s.start, top.saturating_sub(s.depth))
                })
                .sum()
        };
        let use_depth = !matches!(self.guide, Guide::Shelf | Guide::Balanced | Guide::Contact);
        let mut cached = (0, 0);
        for (i, step) in band.iter().enumerate() {
            if self.focus == Focus::StartLowest && step.depth != lowest {
                continue;
            }
            let left = if i == 0 { u32::MAX } else { band[i - 1].depth };
            if step.depth >= left || board.h - step.depth < shortest {
                continue;
            }
            let x = step.start;
            // Each candidate must touch the left obstacle. A higher
            // step inside the span would lift it above that obstacle.
            let mut end = board.w;
            let mut edge = if self.focus == Focus::SpanLowest {
                board.w
            } else {
                x
            };
            for s in &band[i..] {
                if s.depth >= left {
                    end = s.start;
                    break;
                }
                if s.depth == lowest {
                    edge = edge.min(s.start);
                }
            }
            if edge >= end || end - x < shortest {
                continue;
            }
            // Exact orientation masks were already charged above. Discard
            // only entire size bands outside the admissible range.
            let (normal, turned) = if end - x < board.w || edge > x || step.depth != 0 {
                let hi = board.h - step.depth;
                (
                    normal & moves.x.range(edge - x, end - x) & moves.y.through(hi),
                    turned & moves.y.range(edge - x, end - x) & moves.x.through(hi),
                )
            } else {
                (normal, turned)
            };
            for (rotated, mut pending) in [(false, normal), (true, turned)] {
                while pending != 0 {
                    let id = pending.trailing_zeros() as usize;
                    pending &= pending - 1;
                    let p = self.parts[id];
                    let (w, h) = if rotated { (p.h, p.w) } else { (p.w, p.h) };
                    if x + w > end || x + w <= edge || step.depth + h > board.h {
                        continue;
                    }
                    let used = node.used + area(w, h);
                    // Start with a flat span. Each subsequent step replaces
                    // only the suffix to its right, using the previous depth.
                    let mut y = step.depth;
                    let mut covered = area(w, y);
                    let mut j = i + 1;
                    while j < band.len() && band[j].start < x + w {
                        let span = x + w - band[j].start;
                        covered =
                            covered - area(span, band[j - 1].depth) + area(span, band[j].depth);
                        y = y.max(band[j].depth);
                        j += 1;
                    }
                    if y + h > board.h {
                        continue;
                    }

                    let lost = waste + area(w, y) - covered;
                    if lost > self.slack {
                        continue;
                    }
                    let r = Rect {
                        x,
                        y,
                        right: x + w,
                        bottom: y + h,
                    };
                    // A strip narrower than every remaining side at the
                    // far edge, or trapped between two steps, cannot be used.
                    let mut trapped = 0;
                    if board.h - r.bottom < shortest {
                        trapped += area(w, board.h - r.bottom);
                    }
                    let gap = band.get(j).map_or(board.w, |s| s.start) - r.right;
                    if gap > 0 && gap < shortest {
                        let depth = band.get(j).map_or(r.bottom, |s| s.depth.min(r.bottom));
                        trapped += area(gap, depth.saturating_sub(band[j - 1].depth));
                    }
                    if lost + trapped > self.slack {
                        continue;
                    }

                    let bottom = if open {
                        r.bottom
                    } else {
                        node.bottom.max(r.bottom)
                    };
                    let slack = closed + area(board.w, bottom) - used - lost;
                    // Every point directly below the piece is at
                    // most y. Subtract that span from the whole band.
                    let below = if use_depth && band.len() > 1 {
                        let top = base_top.max(y);
                        if top != cached.0 {
                            cached = (top, below_at(top));
                        }
                        cached.1 - (area(w, top) - covered)
                    } else {
                        0
                    };
                    let mut cost = self.guide.score(used, sheet, lost, trapped, below, slack);
                    if matches!(self.guide, Guide::Contact) {
                        // Half the change in exposed perimeter. Credit shared
                        // edges with the contour and each wall of the sheet.
                        let mut contact = left.min(r.bottom) - y;
                        for t in i..j {
                            if band[t].depth == y {
                                contact +=
                                    band.get(t + 1).map_or(board.w, |s| s.start).min(r.right)
                                        - band[t].start;
                            }
                        }
                        if r.bottom == board.h {
                            contact += w;
                        }
                        if gap == 0 {
                            let depth = band.get(j).map_or(board.h, |s| s.depth);
                            contact += depth.min(r.bottom).saturating_sub(y);
                        }
                        cost += (i64::from(w + h) - i64::from(contact))
                            * i64::from(board.w.min(board.h));
                    }

                    out.push(Branch {
                        parent: parent as u16,
                        cost,
                        id: id as u16,
                        rect: r,
                        rotated,
                        lost,
                        open,
                    });
                }
            }
        }
    }

    fn search(&self, width: usize, slicing: bool, budget: &mut usize) -> Option<Layout> {
        self.find(width, slicing, budget, &mut Workspace::default())
    }

    fn find(
        &self,
        width: usize,
        slicing: bool,
        budget: &mut usize,
        cache: &mut Workspace,
    ) -> Option<Layout> {
        let last = (self.pages.is_empty() && self.focus == Focus::StartLowest && self.target == 2)
            .then_some(Remainder {
                width: 112,
                guide: Guide::Density,
                focus: Focus::StartLowest,
            });
        self.walk(width, slicing, budget, None, last, cache)
    }

    fn try_last_sheet(
        &self,
        node: &State,
        slicing: bool,
        budget: &mut usize,
        tried: &mut HashSet<u128>,
        last: Remainder,
    ) -> Option<Layout> {
        if *budget == 0
            || node.used + self.slack < area(self.board.w, self.board.h)
            || (matches!(self.guide, Guide::Contact)
                && 2 * node.used + self.slack < 2 * area(self.board.w, self.board.h))
            || !tried.insert(node.pending)
        {
            return None;
        }
        // Even a full first sheet cannot help if the remaining widths
        // or heights require two more sheets.
        let items = self
            .parts
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| (node.pending & (1u128 << i) != 0).then_some(p))
            .collect::<Vec<_>>();
        if super::sheet_bound(&items, self.board, 2) > 1 {
            return None;
        }
        let tail = Beam {
            board: self.board,
            pages: Vec::new(),
            parts: self.parts,
            predecessor: self.predecessor.clone(),
            guide: last.guide,
            target: 2,
            slack: self.slack,
            focus: last.focus,
        };
        tail.resume(last.width, slicing, budget, Some(node), None)
    }

    // When the two boards are nearly full, a promising first sheet
    // can leave an awkward remainder. Give each distinct remainder a
    // separate, smaller beam within the same probe budget. Only the
    // two-sheet pass uses this path and it recurses at most once.
    fn resume(
        &self,
        width: usize,
        slicing: bool,
        budget: &mut usize,
        first: Option<&State>,
        last: Option<Remainder>,
    ) -> Option<Layout> {
        self.walk(
            width,
            slicing,
            budget,
            first,
            last,
            &mut Workspace::default(),
        )
    }
    fn walk(
        &self,
        width: usize,
        slicing: bool,
        budget: &mut usize,
        first: Option<&State>,
        last: Option<Remainder>,
        cache: &mut Workspace,
    ) -> Option<Layout> {
        if !(1..=usize::from(u16::MAX)).contains(&width) || !(1..=128).contains(&self.parts.len()) {
            return None;
        }
        let options: Vec<_> = (0..self.pages.len().max(1))
            .map(|i| Orientations::new(self.parts, self.page(i).0))
            .collect();
        let mut tried = HashSet::new();
        cache.reset(width);
        let Workspace {
            first: mut_frontier,
            second: mut_next,
            moves: actions,
            cuts: scratch,
        } = cache;
        let (mut frontier, mut next) = (mut_frontier, mut_next);
        frontier[0].pending = u128::MAX >> (128 - self.parts.len());
        frontier[0].skyline.extend(EMPTY);
        // Placing the representative unlocks the next equal copy.
        // This replaces a scan of all copies at every expansion, in
        // valley tests and in the last-sheet feasibility check.
        let mut next_match = [0u128; 128];
        for (i, &pred) in self.predecessor.iter().enumerate() {
            if pred != 0 {
                next_match[pred.trailing_zeros() as usize] = 1u128 << i;
            } else {
                frontier[0].ready |= 1u128 << i;
            }
        }
        if let Some(first) = first {
            frontier[0].layout = first.layout.clone();
            frontier[0].layout.ends.push(first.layout.placed.len());
            frontier[0].used = first.used;
            frontier[0].pending = first.pending;
            frontier[0].ready = first.ready;
            frontier[0].lost = area(self.board.w, self.board.h) - first.used;
        }
        let mut count = 1;
        // Avoid comparing every pair of states in a wide beam. Chain
        // candidates with identical remaining IDs and compare their
        // actual contours. Hash collisions cannot suppress a state.
        let indexed = width >= 32;
        let mut heads = HashMap::<u128, usize>::with_capacity(if indexed { width } else { 0 });
        let mut chain = vec![0usize; if indexed { width } else { 0 }];
        let compare = |a: &Branch, b: &Branch| {
            a.cost.cmp(&b.cost).then_with(|| {
                let key =
                    |v: &Branch| (Reverse(v.rect.area()), v.parent, v.id, v.rect.x, v.rotated);
                key(a).cmp(&key(b))
            })
        };
        let trim = |v: &mut Vec<Branch>| {
            if v.len() > width * 6 {
                v.select_nth_unstable_by(width * 6, compare);
                v.truncate(width * 6);
            }
        };
        for _ in 0..self.parts.len() {
            if crate::admission::cancelled() {
                return None;
            }
            actions.clear();
            heads.clear();
            for (i, node) in frontier[..count].iter().enumerate() {
                let n = actions.len();
                self.expand(i, node, false, &options, actions, budget);
                // Film pages can have different lengths. If no piece fits
                // on an empty page, this ordering is infeasible. Closing it
                // would leave a zero-length slice in the scored layout.
                if n == actions.len()
                    && node.layout.ends.len() + 1 < self.target
                    && node.layout.placed.len() > node.layout.ends.last().copied().unwrap_or(0)
                {
                    if let Some(last) = last {
                        if let Some(result) =
                            self.try_last_sheet(node, slicing, budget, &mut tried, last)
                        {
                            return Some(result);
                        }
                    } else {
                        self.expand(i, node, true, &options, actions, budget);
                    }
                }
                if *budget == 0 {
                    return None;
                }
                if actions.len() > 8192 {
                    trim(actions);
                }
            }

            // Materialize only the most promising children. Keep some
            // spares for duplicates and branches without a full cut.
            let mut size = 0;
            let mut sorted = 0;
            let cap = actions.len().min(width * 6);
            for index in 0..cap {
                if index == sorted {
                    // Materialize the next group only if symmetry or cut
                    // checks rejected too many choices in the first one.
                    let batch = (width + width / 4).min(cap - index);
                    let rest = &mut actions[index..];
                    if batch <= 3 {
                        for i in 0..batch {
                            let tail = &mut rest[i..];
                            let k = tail
                                .iter()
                                .enumerate()
                                .min_by(|a, b| compare(a.1, b.1))
                                .unwrap()
                                .0;
                            tail.swap(0, k);
                        }
                    } else {
                        if rest.len() > batch {
                            rest.select_nth_unstable_by(batch, compare);
                        }
                        rest[..batch].sort_unstable_by(compare);
                    }
                    sorted += batch;
                }
                let action = actions[index];
                let (accepted, rest) = next.split_at_mut(size);
                let child = &mut rest[0];
                let parent = &frontier[usize::from(action.parent)];
                let page = parent.layout.ends.len() + usize::from(action.open);
                child.place(parent, action, self.page(page).0);
                child.ready = (parent.ready & child.pending) | next_match[usize::from(action.id)];
                if self.focus != Focus::Any
                    && !child
                        .close_gaps(self, &options[if self.pages.is_empty() { 0 } else { page }])
                {
                    continue;
                }
                let duplicate = |a: &State| {
                    a.pending == child.pending
                        && a.skyline == child.skyline
                        && a.layout.ends.len() == child.layout.ends.len()
                };
                let mut repeat = false;
                if indexed {
                    let mut prior = heads.get(&child.pending).copied().unwrap_or(usize::MAX);
                    while prior < size {
                        if duplicate(&accepted[prior]) {
                            repeat = true;
                            break;
                        }
                        prior = chain[prior];
                    }
                } else {
                    repeat = accepted.iter().any(duplicate);
                }
                if repeat {
                    continue;
                }
                if child.layout.ends.len() + 1 == self.target && !child.can_finish(self) {
                    continue;
                }
                // Appending a new row/column makes a full cut obvious.
                // With at most three disjoint rectangles a cut always
                // exists: connecting both projections would require four
                // overlapping pairs among just three distinct pairs.
                if slicing
                    && !action.open
                    && action.rect.y < parent.bottom
                    && !parent
                        .skyline
                        .last()
                        .is_some_and(|s| s.depth == 0 && action.rect.x >= s.start)
                {
                    let start = child.layout.ends.last().copied().unwrap_or(0);
                    scratch.clear();
                    scratch.extend(child.layout.placed[start..].iter().map(|p| p.rect));
                    if scratch.len() > 3
                        && !through_cuts(scratch, &|r, horizontal| {
                            if horizontal {
                                (r.y, r.bottom)
                            } else {
                                (r.x, r.right)
                            }
                        })
                    {
                        continue;
                    }
                }
                if child.pending == 0 {
                    child.layout.ends.push(self.parts.len());
                    return Some(std::mem::take(&mut child.layout));
                }
                if indexed {
                    chain[size] = heads.insert(child.pending, size).unwrap_or(usize::MAX);
                }
                size += 1;
                if size == width {
                    break;
                }
            }
            if size == 0 {
                return None;
            }
            count = size;
            std::mem::swap(&mut frontier, &mut next);
        }
        None
    }
}

impl State {
    fn close_gaps(&mut self, beam: &Beam, moves: &Orientations) -> bool {
        if self.pending == 0 {
            return true;
        }
        let board = beam.page(self.layout.ends.len()).0;
        let pending = self.ready;
        self.raise_valleys(board, beam.slack, |width, height| {
            let mut mask = pending
                & ((moves.normal & moves.x.through(width) & moves.y.through(height))
                    | (moves.turned & moves.y.through(width) & moves.x.through(height)));
            while mask != 0 {
                let p = beam.parts[mask.trailing_zeros() as usize];
                mask &= mask - 1;
                if p.w <= width && p.h <= height || p.rotate && p.h <= width && p.w <= height {
                    return true;
                }
            }
            false
        })
    }

    fn raise_valleys(&mut self, board: Board, slack: u64, fits: impl Fn(u32, u32) -> bool) -> bool {
        // A valley narrower than all parts that can still fit vertically
        // is irrevocable waste up to the lower of its two shoulders.
        let mut i = 0;
        while i < self.skyline.len() {
            let step = self.skyline[i];
            let j = i + 1;
            let (end, right) = self
                .skyline
                .get(j)
                .map_or((board.w, board.h), |q| (q.start, q.depth));
            let left = if i == 0 {
                board.h
            } else {
                self.skyline[i - 1].depth
            };
            let stop = left.min(right);
            if step.depth >= stop {
                i += 1;
                continue;
            }
            let width = end - step.start;
            let height = board.h - step.depth;
            if fits(width, height) {
                i += 1;
                continue;
            }
            self.lost += area(width, stop - step.depth);
            if self.lost > slack {
                return false;
            }
            self.skyline[i].depth = stop;
            self.bottom = self.bottom.max(stop);
            if j < self.skyline.len() && right == stop {
                self.skyline.remove(j);
            }
            if i > 0 && left == stop {
                self.skyline.remove(i);
                i -= 1;
            }
        }
        true
    }

    fn place(&mut self, parent: &Self, action: Branch, board: Board) {
        let p = Placed {
            id: usize::from(action.id),
            rect: action.rect,
            rotated: action.rotated,
        };
        let r = p.rect;
        self.layout.placed.clone_from(&parent.layout.placed);
        self.layout.ends.clone_from(&parent.layout.ends);
        if action.open {
            self.layout.ends.push(self.layout.placed.len());
        }
        self.layout.placed.push(p);
        self.pending = parent.pending & !(1 << p.id);
        self.lost = action.lost;
        self.used = parent.used + r.area();
        self.bottom = if action.open {
            r.bottom
        } else {
            parent.bottom.max(r.bottom)
        };
        self.last_top = if action.open {
            r.y
        } else {
            r.y.max(parent.last_top)
        };

        // Preserve the contour outside [x, right), merging adjacent steps
        // of equal depth. The last step implicitly ends at the board edge.
        let base = if action.open {
            &EMPTY[..]
        } else {
            &parent.skyline
        };
        self.skyline.clear();
        let mut i = 0;
        while i < base.len() && base[i].start < r.x {
            self.skyline.push(base[i]);
            i += 1;
        }
        if self.skyline.last().is_none_or(|s| s.depth != r.bottom) {
            self.skyline.push(Step {
                start: r.x,
                depth: r.bottom,
            });
        }
        while i < base.len() && base[i].start < r.right {
            i += 1;
        }
        if r.right < board.w && (i == base.len() || base[i].start != r.right) {
            self.skyline.push(Step {
                start: r.right,
                depth: base[i - 1].depth,
            });
        }
        if i < base.len()
            && self
                .skyline
                .last()
                .is_some_and(|s| s.depth == base[i].depth)
        {
            i += 1;
        }
        self.skyline.extend_from_slice(&base[i..]);
    }

    // On the last sheet, each remaining piece must still have at least one
    // possible span. The contour can only move away from the origin.
    fn can_finish(&self, beam: &Beam) -> bool {
        let board = beam.page(beam.target - 1).0;
        let fits = |w: u32, h: u32| {
            let mut left = 0;
            for (i, s) in self.skyline.iter().enumerate() {
                let end = self.skyline.get(i + 1).map_or(board.w, |t| t.start);
                if s.depth + h > board.h {
                    left = end;
                } else if end - left >= w {
                    return true;
                }
            }
            false
        };
        let mut pending = self.ready;
        while pending != 0 {
            let p = beam.parts[pending.trailing_zeros() as usize];
            pending &= pending - 1;
            if !(fits(p.w, p.h) || p.rotate && fits(p.h, p.w)) {
                return false;
            }
        }
        true
    }
}

mod patterns;
mod portfolio;
mod tile;

pub(super) use patterns::cover;
pub(super) use tile::tile;

// Transpose the search frame, never the physical orientation of the
// part. The allowed rotation flag and the placement's rotated bit stay
// attached to the original instance in both frames.
fn orient(mut board: Board, turn: bool) -> Board {
    if turn {
        std::mem::swap(&mut board.w, &mut board.h);
    }
    board
}

fn transpose_parts(parts: &[Part]) -> Vec<Part> {
    parts
        .iter()
        .map(|p| Part {
            w: p.h,
            h: p.w,
            ..*p
        })
        .collect()
}

fn restore_axes(layout: &mut Layout, turn: bool) {
    if turn {
        for p in &mut layout.placed {
            std::mem::swap(&mut p.rect.x, &mut p.rect.y);
            std::mem::swap(&mut p.rect.bottom, &mut p.rect.right);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    Reduce,
    Complete,
    Repair,
}

pub(super) fn find(
    problem: &Problem,
    target: usize,
    quality: CutQuality,
    purpose: Purpose,
) -> Option<Layout> {
    let ordinary = standard(problem, target, quality, purpose);
    let n = problem.parts.len();
    if ordinary.is_some()
        || purpose != Purpose::Reduce
        || !(3..=64).contains(&target)
        || !(25..=64).contains(&n)
        || problem.slicing()
    {
        return ordinary;
    }
    let board = problem.board;
    let used = problem.parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let slack = (area(board.w, board.h) * target as u64).checked_sub(used)?;
    canonical_front(problem, target, slack)
}

fn standard(
    problem: &Problem,
    target: usize,
    quality: CutQuality,
    purpose: Purpose,
) -> Option<Layout> {
    use Guide::*;
    let repair = purpose == Purpose::Repair;
    let n = problem.parts.len();
    if !(2..=128).contains(&n) || !(1..=64).contains(&target) {
        return None;
    }
    let board = problem.board;
    let required = problem.parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let slack = (area(board.w, board.h) * target as u64).checked_sub(required)?;
    let mut beam = Beam {
        board,
        parts: &problem.parts,
        focus: Focus::Any,
        guide: Compact,
        target,
        slack,
        pages: Vec::new(),
        predecessor: predecessors(&problem.parts),
    };
    // When copies dominate, a broad, cuttable pass can cheaply find
    // patterns that repeat across several pages.
    let copies = beam.predecessor.iter().filter(|&&m| m != 0).count();
    let turned = std::cell::OnceCell::new();
    let normalize = matches!(problem.goal, Goal::Feed { .. }) && board.w > board.h;
    let mut workspace = Workspace::default();
    let mut trial = |width, guide, turn, slicing, focus, budget: &mut usize| -> Option<Layout> {
        beam.focus = focus;
        beam.guide = guide;

        beam.board = orient(board, turn);
        beam.parts = if turn {
            turned.get_or_init(|| transpose_parts(&problem.parts))
        } else {
            &problem.parts
        };
        let mut layout = beam.find(width, slicing, budget, &mut workspace)?;
        restore_axes(&mut layout, turn);
        Some(layout)
    };

    // The mask holds 128 individual copies. Above 64, limit the search
    // to two passes. Keep at most 64 pages for bounded guide arithmetic.
    if n > 64 {
        // For long mixed orders try narrow fronts before parallel columns.
        let mut budget = if problem.slicing() { 320_000 } else { 90_000 };
        let turn = board.w > board.h;
        return trial(
            4,
            Edge,
            turn,
            problem.slicing(),
            Focus::StartLowest,
            &mut budget,
        )
        .or_else(|| {
            trial(
                64,
                Balanced,
                !turn,
                problem.slicing(),
                Focus::CloseGaps,
                &mut budget,
            )
        });
    }
    let automatic_feed = matches!(problem.goal, Goal::Feed { explicit: false });
    if !repair {
        // A long order with many distinct parts benefits from working
        // down either axis before opening another sheet.
        if n >= 16
            && target >= 3
            && copies * 3 < n
            && matches!(problem.goal, Goal::Sheet { slicing: false, .. })
        {
            let mut early = 56_000;
            for (width, guide, turn, focus) in [
                (3, Balanced, true, Focus::SpanLowest),
                (5, Shelf, false, Focus::StartLowest),
            ] {
                if let Some(result) = trial(
                    width,
                    guide,
                    turn ^ (board.w > board.h),
                    false,
                    focus,
                    &mut early,
                ) {
                    return Some(result);
                }
            }
        }
        let mut budget = match (quality, target, n, problem.slicing()) {
            (CutQuality::Max, ..) => 180_000,
            (_, 1..=2, ..) => 74_000,
            (_, _, ..=24, _) => 40_000,
            (_, _, _, true) => 180_000,
            _ => 94_000,
        };
        let short = quality != CutQuality::Max && matches!(problem.goal, Goal::Sheet { .. });
        for &(width, guide, turn, focus) in portfolio::quick(problem.slicing(), target, n, short) {
            if budget == 0 {
                break;
            }
            if let Some(layout) = trial(
                width,
                guide,
                turn ^ (board.w > board.h),
                problem.slicing(),
                focus,
                &mut budget,
            ) {
                return Some(layout);
            }
        }
        if target >= 3 && n <= 24 && (copies * 2 >= n || quality == CutQuality::Max) {
            let mut small = 80_000;
            if let Some(result) = trial(128, Density, normalize, true, Focus::Any, &mut small) {
                return Some(result);
            }
            if !normalize && board.w > board.h {
                if let Some(result) = trial(128, Density, true, true, Focus::Any, &mut 80_000) {
                    return Some(result);
                }
            }
        }
        // Try fitting missing copies into the same stock. A short
        // shelf search is enough to justify the extra work in fast mode.
        if purpose == Purpose::Complete && target >= 3 && !problem.slicing() {
            let mut top_up = 32_000;
            for (width, guide, turn) in [(2, Shelf, false), (5, Waste, false), (8, Shelf, true)] {
                if let Some(result) = trial(
                    width,
                    guide,
                    turn ^ (board.w > board.h),
                    false,
                    Focus::SpanLowest,
                    &mut top_up,
                ) {
                    return Some(result);
                }
            }
        }
        // A tight multi-sheet order can block the last few placements.
        // On cuttable jobs allow two extra passes within the tier.
        if n > 24 && target >= 3 && slack * 10 <= area(board.w, board.h) * target as u64 {
            let turn = board.w > board.h;
            if !problem.slicing() {
                let mut extra = 22_000;
                if let Some(result) = trial(10, Edge, turn, false, Focus::SpanLowest, &mut extra) {
                    return Some(result);
                }
            } else {
                // In a dense cut tree, longer lists benefit from closing
                // unusable valleys before selecting the next branch.
                let trials = if n <= 32 {
                    [
                        (44, Coverage, turn, Focus::SpanLowest),
                        (50, Balanced, turn, Focus::Any),
                    ]
                } else {
                    [
                        (17, Waste, !turn, Focus::CloseGaps),
                        (34, Compact, turn, Focus::CloseGaps),
                    ]
                };
                let mut extra = if n <= 32 { 160_000 } else { 246_000 };
                for (width, guide, transpose, focus) in trials {
                    if let Some(result) = trial(width, guide, transpose, true, focus, &mut extra) {
                        return Some(result);
                    }
                }
                // A wider shelf frontier is useful when several narrow
                // columns have to be completed on each remaining sheet.
                if quality != CutQuality::Max && n >= 8 * target && copies * 4 >= n {
                    if let Some(result) =
                        trial(160, Shelf, turn, true, Focus::SpanLowest, &mut 305_000)
                    {
                        return Some(result);
                    }
                }
            }
        }
        if quality != CutQuality::Max && !automatic_feed {
            if target == 2 {
                return dense_pair(problem, slack, copies);
            }
            return None;
        }
    }
    if !repair && quality == CutQuality::Max {
        let mut extra = 1_700_000;
        for &(width, guide, turn, focus) in portfolio::deep(problem.slicing(), target) {
            if extra == 0 {
                break;
            }
            if let Some(layout) = trial(
                width,
                guide,
                turn ^ (board.w > board.h),
                problem.slicing(),
                focus,
                &mut extra,
            ) {
                return Some(layout);
            }
        }
    }
    // Only an incumbent without a full cut tree can spend the larger
    // repair budget. Otherwise extend the common prefix by quality tier.
    use portfolio::{Frontier::*, FREE, SLICING};
    let small_sheet = target == 1 && n <= 24;
    let (rules, mut budget) = if repair {
        (portfolio::REPAIR, 10_000_000)
    } else if automatic_feed {
        let budget = match target {
            1 if small_sheet => 84_000,
            2 if n <= 24 => 74_000,
            _ => 0,
        };
        (portfolio::FEED, budget)
    } else if problem.slicing() {
        (SLICING, 3_000_000)
    } else {
        (
            FREE,
            match n {
                ..=28 => 1_000_000,
                29..=40 => 2_500_000,
                _ => 5_500_000,
            },
        )
    };
    for &(width, guide, turn, frontier) in rules {
        if budget == 0 {
            break;
        }
        match frontier {
            OneSheet if target != 1 => continue,
            SmallSheet if !small_sheet => continue,
            _ => {}
        }
        let slicing = problem.slicing() || matches!(frontier, Cuttable);
        if let Some(layout) = trial(
            width,
            guide,
            turn ^ normalize,
            slicing,
            Focus::Any,
            &mut budget,
        ) {
            return Some(layout);
        }
    }
    // A dense order can strand the last few parts between narrow
    // columns. Bridge the lowest valley and charge irrecoverable gaps
    // immediately. Keep the same through-cut checks as the main beam.
    if !repair
        && quality == CutQuality::Max
        && target >= 3
        && slack * 10 <= area(board.w, board.h) * target as u64
    {
        let mut reserve = 800_000;
        for (width, guide, focus) in [
            (
                if problem.slicing() { 24 } else { 16 },
                Edge,
                Focus::CloseGaps,
            ),
            (256, Shelf, Focus::SpanLowest),
        ] {
            if let Some(result) = trial(
                width,
                guide,
                board.w > board.h,
                problem.slicing(),
                focus,
                &mut reserve,
            ) {
                return Some(result);
            }
        }
        return None;
    }
    // With just two boards and at most ten percent spare area, a
    // narrow inaccessible strip can decide feasibility on the last sheet.
    // For short feed jobs a separate search on the remaining pieces
    // avoids spending a wide beam on the same second sheet repeatedly.
    if !problem.slicing()
        && (quality == CutQuality::Max || (automatic_feed && n > 24))
        && target == 2
        && n <= 32
        && slack * 5 <= area(board.w, board.h)
    {
        let mut pair_budget = 3_200_000;
        if let Some(result) = trial(
            384,
            Shelf,
            board.w <= board.h,
            false,
            Focus::SpanLowest,
            &mut pair_budget,
        )
        .or_else(|| {
            trial(
                256,
                Edge,
                board.w > board.h,
                false,
                Focus::StartLowest,
                &mut pair_budget,
            )
        }) {
            return Some(result);
        }
    }
    if !repair && target == 2 {
        return dense_pair(problem, slack, copies);
    }
    None
}

// Reset the beam for each distinct set of remaining parts. A very
// narrow first pass is enough when the second sheet can be filled
// independently. In max mode try this after the deeper joint search.
fn dense_pair(problem: &Problem, slack: u64, copies: usize) -> Option<Layout> {
    use Guide::*;
    let slicing = match problem.goal {
        Goal::Sheet { slicing, .. } => slicing,
        // The narrow two-sheet pass also works across explicit row
        // directions. Only a smaller load count can replace those rows.
        Goal::Feed { .. } => false,
        _ => return None,
    };
    let n = problem.parts.len();
    let turn = problem.board.w > problem.board.h;
    let board = orient(problem.board, turn);
    let sheet = area(board.w, board.h);
    if slicing {
        // With few repeated pieces and little slack this wider second
        // pass seldom completes. Reserve it for more promising pairs.
        if !(28..=48).contains(&n) || slack * 4 > sheet || (copies * 8 < n && slack * 5 < sheet) {
            return None;
        }
    } else if !(12..=40).contains(&n) || slack * 5 > sheet {
        return None;
    }
    let transposed;
    let parts = if turn {
        transposed = transpose_parts(&problem.parts);
        &transposed
    } else {
        &problem.parts
    };
    let mut beam = Beam {
        board,
        parts,
        target: 2,
        slack,
        pages: Vec::new(),
        predecessor: predecessors(&problem.parts),
        guide: Balanced,
        focus: Focus::CloseGaps,
    };
    let mut layout = if slicing {
        beam.guide = Tight;
        beam.focus = Focus::SpanLowest;
        let last = Remainder {
            width: 24,
            guide: Balanced,
            focus: Focus::CloseGaps,
        };
        beam.resume(40, true, &mut 260_000, None, Some(last))?
    } else {
        let last = Remainder {
            width: 12,
            guide: Density,
            focus: Focus::SpanLowest,
        };
        beam.resume(2, false, &mut 16_000, None, Some(last))
            .or_else(|| {
                if n > 24 {
                    return None;
                }
                beam.guide = Contact;
                beam.focus = Focus::StartLowest;
                beam.search(48, false, &mut 84_000)
            })?
    };
    restore_axes(&mut layout, turn);
    Some(layout)
}

// Retry a narrow beam with the long sides of freely rotatable parts
// parallel to the long side of the sheet. Undo this per-part choice
// after restoring the global axes, keeping original IDs and locks.
fn canonical_front(problem: &Problem, target: usize, slack: u64) -> Option<Layout> {
    use Guide::*;
    let board = problem.board;
    let landscape = board.w > board.h;
    let swap = |a: &Part| a.rotate && a.w != a.h && (a.w > a.h) != landscape;
    if !problem.parts.iter().any(swap) {
        return None;
    }
    let mut parts = problem.parts.clone();
    for a in &mut parts {
        if swap(a) {
            std::mem::swap(&mut a.w, &mut a.h);
        }
    }
    let other = transpose_parts(&parts);
    let mut budget = 40_000usize;
    let mut beam = Beam {
        board,
        parts: &parts,
        focus: Focus::Any,
        guide: Compact,
        target,
        slack,
        pages: Vec::new(),
        predecessor: predecessors(&parts),
    };
    let n = parts.len();
    let extra = [(10, Edge, false, Focus::SpanLowest)];
    for &(width, guide, turn, focus) in portfolio::quick(false, target, n, true)
        .iter()
        .chain(&extra)
    {
        if budget == 0 {
            break;
        }
        if !(3..=10).contains(&width)
            || !matches!(guide, Guide::Waste | Guide::Edge | Guide::Density)
        {
            continue;
        }
        let turn = turn ^ landscape;
        beam.board = orient(board, turn);
        beam.parts = if turn { &other } else { &parts };
        beam.focus = focus;
        beam.guide = guide;
        if let Some(mut found) = beam.search(width, false, &mut budget) {
            restore_axes(&mut found, turn);
            for z in &mut found.placed {
                z.rotated ^= swap(&problem.parts[z.id]);
            }
            return Some(found);
        }
    }
    None
}

fn predecessors(parts: &[Part]) -> Vec<u128> {
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            parts[..i]
                .iter()
                .rposition(|q| {
                    p.rotate == q.rotate
                        && ((p.w == q.w && p.h == q.h) || p.rotate && p.w == q.h && p.h == q.w)
                })
                .map_or(0, |j| 1u128 << j)
        })
        .collect()
}

pub(super) const FILM_TRIALS: usize = portfolio::FILM.len();

/// Capacity consumed by closed pages depends on the tariff band.
/// Try both search axes without changing the table direction.
pub(super) fn film(
    problem: &Problem,
    boards: &[Board],
    guide: usize,
    budget: &mut usize,
) -> Option<Layout> {
    if problem.parts.len() > 64 || boards.is_empty() || *budget == 0 {
        return None;
    }
    let &(width, guide, crosswise, focus) = portfolio::FILM.get(guide)?;
    let turn = crosswise ^ (problem.board.w > problem.board.h);
    let mut capacity = 0;
    let pages = boards
        .iter()
        .map(|&b| {
            let previous = capacity;
            capacity += area(b.w, b.h);
            (orient(b, turn), previous)
        })
        .collect();
    let turned;
    let parts = if turn {
        turned = transpose_parts(&problem.parts);
        &turned
    } else {
        &problem.parts
    };
    let required = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let beam = Beam {
        board: orient(problem.board, turn),
        parts,
        predecessor: predecessors(&problem.parts),
        focus,
        target: boards.len(),
        slack: capacity.checked_sub(required)?,
        pages,
        guide,
    };
    let mut layout = beam.search(width, false, budget)?;
    restore_axes(&mut layout, turn);
    Some(layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swapped_dimensions_only_share_a_predecessor_when_rotation_is_free() {
        let a = Part {
            w: 25,
            h: 60,
            rotate: true,
        };
        let b = Part {
            w: 60,
            h: 25,
            rotate: true,
        };
        let c = Part { rotate: false, ..a };
        let d = Part { rotate: false, ..b };
        assert_eq!(predecessors(&[a, c, d, b, d, a, c]), [0, 0, 0, 1, 4, 8, 2]);
    }

    #[test]
    fn side_index_keeps_every_fitting_size_at_both_band_edges() {
        let parts = std::array::from_fn::<_, 128, _>(|i| Part {
            w: i as u32 + 1,
            h: 128 - i as u32,
            rotate: i % 2 == 0,
        });
        for extent in [1, 15, 32, 63, 64, 65, 99, 128] {
            let index = SideIndex::new(&parts, extent, |p| p.w);
            for hi in 1..=extent {
                let allowed = u128::MAX >> (128 - hi);
                assert_eq!(index.through(hi) & allowed, allowed);
                for lo in 0..hi {
                    let exact = allowed & (u128::MAX << lo);
                    assert_eq!(index.range(lo, hi) & exact, exact);
                }
            }
        }
        let huge = SideIndex::new(&parts, 100_000_000, |p| p.w * 781_250);
        assert!(huge.range(99_999_999, 100_000_000) & (1u128 << 127) != 0);
        let short = SideIndex::new(&parts, 120, |p| p.h);
        assert_eq!(short.through(120) & 255, 0);
    }

    #[test]
    fn shortest_side_tracks_all_available_copies() {
        let board = Board {
            w: 70,
            h: 100,
            gap: 0,
        };
        let parts = [
            Part {
                w: 60,
                h: 40,
                rotate: false,
            },
            Part {
                w: 20,
                h: 75,
                rotate: true,
            },
            Part {
                w: 70,
                h: 20,
                rotate: false,
            },
            Part {
                w: 50,
                h: 55,
                rotate: true,
            },
        ];
        let moves = Orientations::new(&parts, board);
        for mask in 0..1u128 << parts.len() {
            let expected = parts
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1u128 << i) != 0)
                .map(|(_, p)| p.w.min(p.h))
                .min()
                .unwrap_or(u32::MAX);
            assert_eq!(moves.shortest(&parts, mask), expected);
        }
    }

    #[test]
    fn closing_a_valley_preserves_rotatable_parts_and_charges_the_slack_once() {
        let board = Board {
            w: 100,
            h: 120,
            gap: 0,
        };
        let mut beam = Beam {
            board,
            pages: vec![],
            parts: &[Part {
                w: 40,
                h: 15,
                rotate: true,
            }],
            predecessor: vec![0],
            guide: Guide::Density,
            target: 1,
            slack: 900,
            focus: Focus::CloseGaps,
        };
        let mut state = State {
            skyline: vec![
                Step {
                    start: 0,
                    depth: 60,
                },
                Step {
                    start: 42,
                    depth: 10,
                },
                Step {
                    start: 60,
                    depth: 74,
                },
            ],
            pending: 1,
            ready: 1,
            ..Default::default()
        };
        let moves = Orientations::new(beam.parts, beam.board);
        assert!(state.close_gaps(&beam, &moves));
        assert_eq!(state.lost, 0);
        // Once locked, the sole remaining part cannot use the 18-wide valley.
        beam.parts = &[Part {
            w: 40,
            h: 15,
            rotate: false,
        }];
        let mut tight = state.clone();
        let moves = Orientations::new(beam.parts, beam.board);
        assert!(state.close_gaps(&beam, &moves));
        assert_eq!(state.lost, 900);
        assert!(state.close_gaps(&beam, &moves));
        assert_eq!(state.lost, 900);
        beam.slack -= 1;
        assert!(!tight.close_gaps(&beam, &moves));
    }

    #[test]
    fn two_sheet_search_restarts_on_the_remainder_and_keeps_original_ids() {
        let parts = [
            Part {
                w: 100,
                h: 60,
                rotate: false,
            },
            Part {
                w: 100,
                h: 60,
                rotate: false,
            },
            Part {
                w: 40,
                h: 100,
                rotate: true,
            },
            Part {
                w: 40,
                h: 100,
                rotate: true,
            },
        ];
        let beam = Beam {
            board: Board {
                w: 100,
                h: 100,
                gap: 0,
            },
            pages: Vec::new(),
            parts: &parts,
            predecessor: vec![0, 1, 0, 4],
            guide: Guide::Edge,
            target: 2,
            slack: 0,
            focus: Focus::StartLowest,
        };
        let mut budget = 1200;
        let result = beam.search(16, false, &mut budget).unwrap();
        assert_eq!(result.ends, [2, 4]);
        // A failed search can leave live children in both buffers.
        // Neither the previous width nor those placements can carry
        // over to the next root.
        let mut cache = Workspace::default();
        for width in [2, 16, 1, 3, 32, 2] {
            assert!(beam.find(width, true, &mut 2, &mut cache).is_none());
            let mut fresh_budget = 1_200;
            let fresh = beam.search(width, true, &mut fresh_budget);
            let mut reused_budget = 1_200;
            let reused = beam.find(width, true, &mut reused_budget, &mut cache);
            let positions = |layout: Layout| {
                let parts: Vec<_> = layout
                    .placed
                    .iter()
                    .map(|a| {
                        (
                            a.id,
                            a.rotated,
                            a.rect.x,
                            a.rect.y,
                            a.rect.right,
                            a.rect.bottom,
                        )
                    })
                    .collect();
                (layout.ends, parts)
            };
            assert_eq!(fresh.map(positions), reused.map(positions));
            assert_eq!(fresh_budget, reused_budget);
        }
        let mut seen = [false; 4];
        for sheet in result.sheets() {
            assert!(!sheet[0].rect.intersects(sheet[1].rect));
            for p in sheet {
                assert!(!std::mem::replace(&mut seen[p.id], true));
                assert_eq!(p.rotated, p.id >= 2);
                assert!(p.rect.right <= 100 && p.rect.bottom <= 100);
            }
        }
        let last = Remainder {
            width: 8,
            guide: Guide::Balanced,
            focus: Focus::CloseGaps,
        };
        let constrained = Beam {
            guide: Guide::Contact,
            ..beam
        };
        let alternate = constrained
            .resume(4, true, &mut 900, None, Some(last))
            .unwrap();
        assert_eq!(alternate.ends, [2, 4]);
        let mut ids = alternate.placed.iter().map(|p| p.id).collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, [0, 1, 2, 3]);
        let mut tiny = 3;
        assert!(constrained.search(16, false, &mut tiny).is_none());
        assert_eq!(tiny, 0);
    }
}
