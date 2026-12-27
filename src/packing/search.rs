//! Construct one sheet at a time. A fixed order with lookahead one is
//! first-fit decreasing. Wider lookahead chooses both the next part and its
//! orientation/position, so that a short exact match can close a shelf.

use super::{area, units, Board, Effort, Goal, Layout, Part, Placed, Problem, Rect, Score};
use std::cmp::Reverse;

pub(super) mod across;
pub(super) mod joint;

/// Both choices of the first cut leave at most two offcuts.
/// Callers keep their respective insertion and tie-breaking order.
fn offcuts(space: Rect, r: Rect, horizontal: bool) -> [Option<Rect>; 2] {
    [
        (r.right < space.right).then_some(Rect {
            x: r.right,
            bottom: if horizontal { r.bottom } else { space.bottom },
            ..space
        }),
        (r.bottom < space.bottom).then_some(Rect {
            y: r.bottom,
            right: if horizontal { space.right } else { r.right },
            ..space
        }),
    ]
}

#[derive(Clone, Copy)]
enum Order {
    Area,
    Long,
    Short,
    Perimeter,
    Width,
    Height,
    Inset(u32),
    Outset(u32),
    Diagonal,
    Harmonic,
    Noisy,
}

#[derive(Clone, Copy)]
enum Fit {
    ShortSide,
    LongSide,
    Area,
    Bottom,
    Left,
    Box,
    Corner,
}

#[derive(Clone, Copy)]
enum Split {
    MaxRects,
    Horizontal,
    Vertical,
    LargeOffcut,
    ShortAxis,
    Balanced,
}

#[derive(Clone, Copy)]
struct Rule {
    order: Order,
    fit: Fit,
    split: Split,
    lookahead: usize,
}

fn rule(index: usize, slicing: bool) -> Rule {
    use Fit::{Bottom, Box, Corner, Left, LongSide, ShortSide};
    use Order::{Area, Height, Long, Noisy, Perimeter, Short, Width};
    use Split::{Balanced, Horizontal, LargeOffcut, MaxRects, ShortAxis, Vertical};
    // Keep an inexpensive, diverse prefix even for the low-latency tier.
    let (order, fit, split, lookahead) = match index {
        0 => (Area, ShortSide, LargeOffcut, 1),
        1 => (Long, ShortSide, ShortAxis, 1),
        2 => (Area, Bottom, Horizontal, 1),
        3 => (Short, Fit::Area, Vertical, 1),
        4 => (Area, Box, Vertical, 1),
        5 => (Area, Left, Vertical, 1),
        6 => (Perimeter, ShortSide, LargeOffcut, 1),
        7 => (Long, Corner, Horizontal, 1),
        8 => (Area, Fit::Area, Balanced, 1),
        9 => (Long, Bottom, Vertical, 1),
        10 => (Short, ShortSide, ShortAxis, 1),
        11 => (Area, ShortSide, Horizontal, 4),
        12 => (Height, Bottom, Horizontal, 1),
        13 => (Width, Left, Vertical, 1),
        14 => (Area, Corner, ShortAxis, 1),
        15 => (Long, Left, Horizontal, 1),
        16 => (Area, LongSide, LargeOffcut, 1),
        17 => (Short, Bottom, Balanced, 1),
        18 => (Perimeter, Fit::Area, ShortAxis, 1),
        19 => (Area, ShortSide, Vertical, 16),
        20 => (Long, Box, Balanced, 1),
        21 => (Perimeter, Bottom, ShortAxis, 1),
        22 => (Height, ShortSide, Horizontal, 1),
        23 => (Width, ShortSide, Vertical, 1),
        _ => (
            Noisy,
            [
                ShortSide,
                Fit::Area,
                Bottom,
                ShortSide,
                Left,
                Corner,
                Box,
                LongSide,
            ][index % 8],
            [Horizontal, LargeOffcut, Vertical, ShortAxis, Balanced][index % 5],
            if index.is_multiple_of(7) { 3 } else { 1 },
        ),
    };
    Rule {
        order,
        fit,
        split: if slicing { split } else { MaxRects },
        lookahead,
    }
}

fn arrange(parts: &[Part], order: &mut [usize], sort: Order, seed: &mut u64, keys: &mut [u64]) {
    for (i, p) in parts.iter().enumerate() {
        order[i] = i;
        let (w, h) = (p.w, p.h);
        let longest = w.max(h) as u64;
        let shortest = w.min(h) as u64;
        keys[i] = match sort {
            Order::Area => area(w, h),
            Order::Long => (longest << 32) | shortest,
            Order::Short => (shortest << 32) | longest,
            Order::Perimeter => ((longest + shortest) << 32) | shortest,
            Order::Height => (h as u64) << 32 | w as u64,
            Order::Width => (w as u64) << 32 | h as u64,
            Order::Inset(q) => area(w - q, h - q),
            Order::Outset(q) => area(w, h) + u64::from(q) * (longest + shortest),
            Order::Diagonal => longest * longest + shortest * shortest,
            Order::Harmonic => area(w, h) / (longest + shortest),
            Order::Noisy => {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 7;
                *seed ^= *seed << 17;
                (area(w, h) / 1024 + 1) * (512 + (*seed % 1024))
            }
        };
    }
    order.sort_unstable_by_key(|&i| (Reverse(keys[i]), i));
}

impl Fit {
    #[inline]
    fn score(self, board: Board, slot: Rect, r: Rect, extent: (u32, u32)) -> (u64, u64) {
        let dx = slot.right - r.right;
        let dy = slot.bottom - r.bottom;
        let x = extent.0.max(r.right);
        let y = extent.1.max(r.bottom);
        match self {
            Self::ShortSide => (dx.min(dy) as u64, dx.max(dy) as u64),
            Self::LongSide => (dx.max(dy) as u64, dx.min(dy) as u64),
            Self::Area => (slot.area() - r.area(), dx.min(dy) as u64),
            Self::Bottom => (r.bottom as u64, r.x as u64),
            Self::Left => (r.right as u64, r.y as u64),
            Self::Box => (area(x, y), dx.min(dy) as u64),
            Self::Corner => (area(x, board.h).min(area(board.w, y)), area(x, y)),
        }
    }
}

#[derive(Clone, Copy)]
struct Choice {
    index: usize,
    slot: usize,
    placed: Placed,
    score: (u64, u64),
}

#[derive(Default, Clone, Copy)]
struct Seen {
    order: u64,
    limit: usize,
    cost: usize,
}

// One row per fit rule, one column per split. This table is local to
// a single solve call with a fixed set of part IDs and board dimensions.
// For a given sheet limit, the bounding area cap also stays constant.
#[derive(Default)]
pub(super) struct Trials {
    seen: [[Seen; 6]; 7],
}

#[derive(Default)]
pub(super) struct Search {
    order: Vec<usize>,
    pending: Vec<bool>,
    limits: Vec<Board>,
    keys: Vec<u64>,
    // Several fit rules share exactly the same part ordering.
    sorted: [Vec<usize>; 3],
    free: Vec<Rect>,
    split: Vec<Rect>,
    seed: u64,
    pub budget: usize,
    pub max_bbox: Option<u64>,
    // MaxRects only. A zero floor leaves the split policy unchanged
    // for joint and across-sheet searches, which own their part sets.
    minimum: (u32, u32),
}

impl Search {
    const INITIAL_SEED: u64 = 0x9e37_79b9_7f4a_7c15;

    pub fn new(count: usize, budget: usize) -> Self {
        Self {
            order: vec![0; count],
            keys: vec![0; count],
            seed: Self::INITIAL_SEED,
            budget,
            ..Self::default()
        }
    }

    /// Reuse storage between different sets of parts, including
    /// successive demand samples which may happen to have the same size.
    fn reset_parts(&mut self, count: usize) {
        self.order.resize(count, 0);
        self.minimum = (0, 0);
        self.keys.resize(count, 0);
        for order in &mut self.sorted {
            order.clear();
        }
    }

    fn set_order(&mut self, parts: &[Part], sort: Order) {
        let slot = if parts.len() < 6 {
            None
        } else {
            match sort {
                Order::Area => Some(0),
                Order::Long => Some(1),
                Order::Short => Some(2),
                _ => None,
            }
        };
        if let Some(i) = slot.filter(|&i| !self.sorted[i].is_empty()) {
            self.order.copy_from_slice(&self.sorted[i]);
            return;
        }
        arrange(parts, &mut self.order, sort, &mut self.seed, &mut self.keys);
        if let Some(i) = slot {
            self.sorted[i].clone_from(&self.order);
        }
    }

    fn choose(
        &mut self,
        parts: &[Part],
        board: Board,
        rule: Rule,
        extent: (u32, u32),
        start: &mut usize,
        end: usize,
    ) -> Option<Choice> {
        let mut best: Option<Choice> = None;
        let mut choices = 0;
        for i in *start..end {
            self.budget = self.budget.saturating_sub(self.free.len() + 1);
            let id = self.order[i];
            let p = parts[id];
            let mut fits = false;
            let may_turn = p.rotate && p.w != p.h;
            for (slot, &space) in self.free.iter().enumerate() {
                let mut offer = |w, h, rotated| {
                    fits = true;
                    let r = Rect {
                        x: space.x,
                        y: space.y,
                        right: space.x + w,
                        bottom: space.y + h,
                    };
                    let score = rule.fit.score(board, space, r, extent);
                    if best.is_none_or(|b| score < b.score) {
                        best = Some(Choice {
                            index: i,
                            slot,
                            placed: Placed {
                                id,
                                rect: r,
                                rotated,
                            },
                            score,
                        });
                    }
                };
                if p.w <= space.width() && p.h <= space.height() {
                    offer(p.w, p.h, false);
                }
                if may_turn && p.h <= space.width() && p.w <= space.height() {
                    offer(p.h, p.w, true);
                }
            }
            if fits {
                choices += 1;
                if choices >= rule.lookahead {
                    break;
                }
            } else if best.is_none() {
                // Both splitting policies only shrink spaces. This prefix
                // cannot fit on this sheet even after more parts are added.
                *start += 1;
            }
        }
        best
    }

    pub fn construct(
        &mut self,
        parts: &[Part],
        board: Board,
        index: usize,
        slicing: bool,
        max_sheets: usize,
        layout: &mut Layout,
    ) -> bool {
        self.build(
            parts,
            board,
            rule(index, slicing),
            index % 2 == 1,
            max_sheets,
            layout,
        )
    }

    fn build(
        &mut self,
        parts: &[Part],
        board: Board,
        rule: Rule,
        small_pending_first: bool,
        max_sheets: usize,
        layout: &mut Layout,
    ) -> bool {
        self.prepare(parts, rule, small_pending_first);
        self.place(parts, board, rule, max_sheets, layout)
    }

    fn prepare(&mut self, parts: &[Part], rule: Rule, small_pending_first: bool) {
        let slicing = !matches!(rule.split, Split::MaxRects);
        // Include both legal orientations in the lower bounds. Even
        // after placing a piece these floors can only be too small,
        // so no fitting position can be discarded. A new demand
        // sample (including one of equal length) resets both floors.
        if !slicing && self.minimum == (0, 0) && parts.len() >= 2 {
            let mut width = u32::MAX;
            let mut height = u32::MAX;
            for part in parts {
                width = width.min(if part.rotate {
                    part.w.min(part.h)
                } else {
                    part.w
                });
                height = height.min(if part.rotate {
                    part.w.min(part.h)
                } else {
                    part.h
                });
            }
            self.minimum = (width, height);
        }
        self.set_order(parts, rule.order);
        if !self.pending.is_empty() {
            // Stable partition preserves the varied size order within
            // each tier. Try the old inventory before pending pieces.
            self.order.sort_by_key(|&id| {
                let p = parts[id];
                let small_first = self.pending[id] && small_pending_first;
                (
                    self.pending[id],
                    if small_first { area(p.w, p.h) } else { 0 },
                )
            });
        }
    }

    // Only the main solve loop can discard a duplicate: it has already
    // tested the earlier result against the same acceptance criteria.
    pub(super) fn distinct(
        &mut self,
        p: &Problem,
        index: usize,
        limit: usize,
        layout: &mut Layout,
        trials: &mut Trials,
    ) -> bool {
        let rule = rule(index, p.slicing());
        self.prepare(&p.parts, rule, index % 2 == 1);
        if rule.lookahead != 1 || !(2..=16).contains(&self.order.len()) {
            return self.place(&p.parts, p.board, rule, limit, layout);
        }
        // Exactly four bits per ID. An equal signature means an equal
        // order. Preparing it above also advances the random stream.
        let code = self
            .order
            .iter()
            .fold(0u64, |code, &id| (code << 4) | id as u64);
        let last = &mut trials.seen[rule.fit as usize][rule.split as usize];
        if last.limit == limit && last.order == code {
            // Leave exactly the same budget for the following trials,
            // even when a tighter limit made the earlier trial fail.
            self.budget = self.budget.saturating_sub(last.cost);
            return false;
        }
        let start = self.budget;
        let found = self.place(&p.parts, p.board, rule, limit, layout);
        *last = Seen {
            order: code,
            limit,
            cost: start - self.budget,
        };
        found
    }

    fn place(
        &mut self,
        parts: &[Part],
        board: Board,
        rule: Rule,
        max_sheets: usize,
        layout: &mut Layout,
    ) -> bool {
        layout.placed.clear();
        layout.ends.clear();
        let mut area_left = self.max_bbox.unwrap_or(u64::MAX);
        let mut head = 0;
        let mut end = parts.len();
        while head < end && layout.ends.len() < max_sheets {
            let board = self.limits.get(layout.ends.len()).copied().unwrap_or(board);
            let last = layout.ends.len() + 1 == max_sheets && self.max_bbox.is_some();
            let previous = end - head;
            let mut start = head;
            let mut extent = (0, 0);
            self.free.clear();
            self.free.push(Rect {
                x: 0,
                y: 0,
                right: board.w,
                bottom: board.h,
            });
            while start < end && !self.free.is_empty() {
                if self.budget == 0 {
                    return false;
                }
                let Some(choice) = self.choose(parts, board, rule, extent, &mut start, end) else {
                    break;
                };
                let r = choice.placed.rect;
                extent = (extent.0.max(r.right), extent.1.max(r.bottom));
                // Every sheet starts with a piece at the usable origin.
                // This envelope cannot shrink when more parts are added.
                // Only prune on the last sheet, once saving one is impossible.
                if last && area(extent.0 - board.gap, extent.1 - board.gap) > area_left {
                    return false;
                }
                // No later part can use the split if this was the last
                // eligible piece. The skipped prefix never fits this sheet.
                if start + 1 < end {
                    match rule.split {
                        Split::MaxRects => self.split_maximal(r),
                        split => self.cut(choice.slot, r, split),
                    }
                }
                layout.placed.push(choice.placed);
                // Keep the remaining order stable. The common first
                // choice can be consumed without copying the entire tail.
                if choice.index == head {
                    head += 1;
                    start += 1;
                } else {
                    self.order.copy_within(choice.index + 1..end, choice.index);
                    end -= 1;
                }
            }
            if previous == end - head {
                return false;
            }
            area_left = area_left.saturating_sub(area(extent.0 - board.gap, extent.1 - board.gap));
            layout.ends.push(layout.placed.len());
        }
        end == head
    }

    fn cut(&mut self, slot: usize, r: Rect, split: Split) {
        let space = self.free.swap_remove(slot);
        let dw = space.right - r.right;
        let dh = space.bottom - r.bottom;
        // Never merge offcuts across an earlier full cut.
        let horizontal = match split {
            Split::Horizontal => true,
            Split::Vertical => false,
            Split::ShortAxis => space.width() <= space.height(),
            Split::LargeOffcut => area(dw, r.height()) <= area(r.width(), dh),
            Split::Balanced => area(dw, r.height()) > area(r.width(), dh),
            Split::MaxRects => unreachable!(),
        };
        self.free
            .extend(offcuts(space, r, horizontal).into_iter().flatten());
    }

    fn split_maximal(&mut self, r: Rect) {
        // With only one free space the piece starts at its upper-left
        // corner. Neither of the two remaining strips contains the other.
        if self.free.len() == 1 {
            let space = self.free[0];
            self.free.clear();
            if r.right + self.minimum.0 <= space.right && r.right < space.right {
                self.free.push(Rect {
                    x: r.right,
                    ..space
                });
            }
            if r.bottom + self.minimum.1 <= space.bottom && r.bottom < space.bottom {
                self.budget = self.budget.saturating_sub(self.free.len());
                self.free.push(Rect {
                    y: r.bottom,
                    ..space
                });
            }
            return;
        }
        self.split.clear();
        self.free.retain(|&s| {
            if !s.intersects(r) {
                return true;
            }
            if s.x < r.x && r.x - s.x >= self.minimum.0 {
                self.split.push(Rect { right: r.x, ..s });
            }
            if s.right > r.right && s.right - r.right >= self.minimum.0 {
                self.split.push(Rect { x: r.right, ..s });
            }
            if s.y < r.y && r.y - s.y >= self.minimum.1 {
                self.split.push(Rect { bottom: r.y, ..s });
            }
            if s.bottom > r.bottom && s.bottom - r.bottom >= self.minimum.1 {
                self.split.push(Rect { y: r.bottom, ..s });
            }
            false
        });
        // Unchanged spaces were maximal already. Only fragments can be
        // redundant, so never compare two unchanged spaces.
        let kept = self.free.len();
        for &s in &self.split {
            self.budget = self.budget.saturating_sub(self.free.len());
            if self.free.iter().any(|f| f.contains(s)) {
                continue;
            }
            let mut i = kept;
            while i < self.free.len() {
                if s.contains(self.free[i]) {
                    self.free.swap_remove(i);
                } else {
                    i += 1;
                }
            }
            self.free.push(s);
        }
    }
}

/// Vary the priority of slender pieces only after the cheaper orders
/// stall. Moving both sides in or out changes the area ranking without
/// changing the actual clearances, stock, or permissible rotations.
pub(super) fn alternate_orders(
    parts: &[Part],
    board: Board,
    slicing: bool,
    target: usize,
) -> Option<Layout> {
    use Fit::{Area, Box, Left, LongSide, ShortSide};
    use Order::{Diagonal, Harmonic, Inset, Outset};
    use Split::{Balanced, LargeOffcut, MaxRects, ShortAxis};
    if !(6..=64).contains(&parts.len()) || target > 12 {
        return None;
    }
    let side = parts.iter().map(|p| p.w.min(p.h)).min()?;
    let rules: &[_] = if slicing {
        &[
            (Diagonal, LongSide, LargeOffcut, 1),
            (Harmonic, LongSide, LargeOffcut, 1),
            (Diagonal, ShortSide, ShortAxis, 1),
            (Harmonic, ShortSide, ShortAxis, 1),
            (Diagonal, Area, Balanced, 1),
            (Outset(side), ShortSide, ShortAxis, 1),
        ]
    } else {
        &[
            (Inset(side / 2), Left, MaxRects, 1),
            (Diagonal, ShortSide, MaxRects, 1),
            (Outset(side), ShortSide, MaxRects, 4),
            (Harmonic, ShortSide, MaxRects, 16),
            (Diagonal, ShortSide, MaxRects, 4),
            (Diagonal, ShortSide, MaxRects, 16),
            (Inset(side * 7 / 8), ShortSide, MaxRects, 16),
            (Outset(side), ShortSide, MaxRects, 16),
            (Harmonic, ShortSide, MaxRects, 4),
            (Harmonic, Box, MaxRects, 1),
            (Inset(side / 5), ShortSide, MaxRects, 4),
            (Inset(side * 3 / 4), ShortSide, MaxRects, 16),
        ]
    };
    let mut search = Search::new(parts.len(), 50_000);
    let mut trial = Layout::default();
    for &(order, fit, split, lookahead) in rules {
        if search.budget == 0 {
            break;
        }
        let rule = Rule {
            order,
            fit,
            split,
            lookahead,
        };
        if search.build(parts, board, rule, false, target, &mut trial) {
            return Some(trial);
        }
    }
    None
}

/// Pack one dense sheet at a time. For high multiplicities use sequential
/// value correction. Repeat each pattern while demand allows, then make
/// parts relegated to poorly filled sheets more valuable on the next pass.
pub(super) fn dense_sheets(
    parts: &[Part],
    board: Board,
    slicing: bool,
    target: usize,
    short: bool,
) -> Option<Layout> {
    let n = parts.len();
    let mut groups = Vec::<Vec<usize>>::new();
    if n >= 64 {
        for (i, p) in parts.iter().enumerate() {
            if let Some(group) = groups.iter_mut().find(|g| {
                let q = parts[g[0]];
                p.w == q.w && p.h == q.h && p.rotate == q.rotate
            }) {
                group.push(i);
            } else {
                groups.push(vec![i]);
                if groups.len() > 32 {
                    break;
                }
            }
        }
    }
    let repeat = !groups.is_empty() && groups.len() <= 32 && groups.len() * 4 <= n;
    if !repeat {
        groups = (0..n).map(|id| vec![id]).collect();
    }
    let capacity = area(board.w, board.h);
    let total = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    // A small fixed sample can strand most of the sheet when a few
    // high-volume items dominate the order. Include about two sheets'
    // demand per shape in that case. For a wider mix, take enough of
    // each type for a full sheet, with fewer orders to bound the cost.
    let sample_by_area = repeat && ((n >= 120 && groups.len() > 10) || (short && !slicing));
    let sample = if repeat && n >= 120 {
        (n / target * 2).clamp(8, 48)
    } else {
        4
    };
    let samples: Vec<_> = groups
        .iter()
        .map(|m| {
            let p = parts[m[0]];
            if sample_by_area {
                (capacity / area(p.w, p.h)).min(64) as usize
            } else {
                sample
            }
        })
        .collect();
    let mut weight = groups
        .iter()
        .map(|m| {
            let p = parts[m[0]];
            if repeat {
                1.0 + 1.4 * area(p.w, p.h) as f64 / capacity as f64
            } else {
                1.0
            }
        })
        .collect::<Vec<_>>();
    let mut cost = vec![0.0; groups.len()];
    let mut demand = vec![0usize; groups.len()];
    let trials = if !repeat || sample_by_area { 48 } else { 96 };
    let (passes, probes) = if !repeat {
        (2, 2_000_000)
    } else if short {
        (3, 3_500_000)
    } else {
        (8, 10_000_000)
    };
    let mut search = Search::new(n, probes);
    let mut trial = Layout::default();
    let mut batch = Vec::with_capacity(n);
    let mut keys = Vec::with_capacity(n);
    let mut best = Vec::new();
    'pass: for pass in 0..passes {
        if !repeat && pass == 1 {
            // Retry with a consistent tie order after the input order
            // failed. Singletons all have the same weight and sample
            // size. Reuse the remaining probe budget.
            if n > 128 || !parts.iter().any(|q| q.rotate && q.w != q.h) {
                return None;
            }
            groups.sort_by_key(|m| {
                let p = parts[m[0]];
                Reverse((area(p.w, p.h), p.w.max(p.h)))
            });
            if groups.iter().enumerate().all(|(i, g)| g[0] == i) {
                return None;
            }
            search.seed = Search::INITIAL_SEED;
        }
        let mut pending = groups.clone();
        let mut left = total;
        let mut stack = Layout::default();
        cost.fill(0.0);
        while left > 0 {
            if !repeat && left > capacity * (target - stack.ends.len()) as u64 {
                continue 'pass;
            }
            batch.clear();
            keys.clear();
            // The repeated pattern is selected from a small sample of
            // each demand type. The actual IDs are consumed on commit.
            for (j, members) in pending.iter().enumerate() {
                for &id in members.iter().take(samples[j]) {
                    batch.push(parts[id]);
                    keys.push(j);
                }
            }
            search.reset_parts(batch.len());
            best.clear();
            let mut high = 0.0;
            let mut packed = 0;
            for index in 0..trials {
                let full = search.construct(&batch, board, index, slicing, 1, &mut trial);
                if search.budget == 0 {
                    return None;
                }
                let score = trial
                    .placed
                    .iter()
                    .map(|p| p.rect.area() as f64 * weight[keys[p.id]])
                    .sum::<f64>();
                if score > high {
                    high = score;
                    best.clone_from(&trial.placed);
                    packed = trial.placed.iter().map(|p| p.rect.area()).sum::<u64>();
                }
                if full {
                    break;
                }
            }
            if best.is_empty() {
                return None;
            }
            demand.fill(0);
            for p in &best {
                demand[keys[p.id]] += 1;
            }
            let copies = demand
                .iter()
                .enumerate()
                .filter(|(_, count)| **count != 0)
                .map(|(i, &count)| pending[i].len() / count)
                .min()?;
            for _ in 0..copies {
                for p in &best {
                    let k = keys[p.id];
                    stack.placed.push(Placed {
                        id: pending[k].pop()?,
                        ..*p
                    });
                    cost[k] += capacity as f64 / packed as f64;
                }
                stack.ends.push(stack.placed.len());
                left -= packed;
            }
        }
        if stack.ends.len() <= target {
            return Some(stack);
        }
        let avg = stack.ends.len() as f64 * capacity as f64 / total as f64;
        for (k, w) in weight.iter_mut().enumerate() {
            let excess = cost[k] / groups[k].len() as f64 - avg;
            *w = (*w * 0.92 + 0.08 + excess * 0.46).clamp(0.82, 1.35);
        }
    }
    None
}

/// When all demand cannot fit, use spare room in the limited stock.
/// Keep every mandatory piece, then maximize the count and area added.
/// A full construction or a strict superset may win, a swap never can.
pub(super) fn recover_some(problem: &Problem, old: &Layout, effort: Effort) -> Option<Layout> {
    let n = problem.parts.len();
    let mut search = Search::new(n, effort.probes.min(160_000));
    search.pending = vec![true; n];
    for p in &old.placed {
        search.pending[p.id] = false;
    }
    let mut layout = Layout::default();
    let mut winner = Layout::default();
    let mut best = None;
    let mut scratch = Vec::new();
    let initial = Score::measure(problem, old, &mut scratch);
    for index in 0..(effort.base + effort.extra).min(96) {
        search.construct(
            &problem.parts,
            problem.board,
            index,
            problem.slicing(),
            old.ends.len(),
            &mut layout,
        );
        if search.budget == 0 {
            break;
        }
        if layout.placed.len() <= old.placed.len()
            || layout
                .placed
                .iter()
                .filter(|p| !search.pending[p.id])
                .count()
                != old.placed.len()
        {
            continue;
        }
        let gap = problem.board.gap;
        let placed_area = layout
            .placed
            .iter()
            .map(|p| area(p.rect.width() - gap, p.rect.height() - gap))
            .sum::<u64>();
        let score = Score::measure(problem, &layout, &mut scratch);
        let key = (
            Reverse(layout.placed.len()),
            Reverse(placed_area),
            score.rank(initial),
        );
        if best.as_ref().is_none_or(|b| &key < b) {
            best = Some(key);
            std::mem::swap(&mut winner, &mut layout);
        }
    }
    best.map(|_| winner)
}

/// Work backwards from the next cheaper film bill. A load that stops
/// before either mark is a shorter sheet for this trial. Enumerate how
/// many loads can end in each of the three tariff bands and try both
/// long-first and short-first orders without changing the table axis.
pub(super) fn target_marks(problem: &Problem, old: &Layout) -> Option<Layout> {
    let Goal::Film { meter, along_x } = &problem.goal else {
        return None;
    };
    if old.placed.len() != problem.parts.len() {
        return None;
    }
    let board = problem.board;
    let (width, length) = if *along_x {
        (board.h, board.w)
    } else {
        (board.w, board.h)
    };
    let [a, b] = meter.lengths_before_marks();
    let cap = |v| units(v).map(|d| length.min(d + board.gap));
    let lengths = [cap(a)?, cap(b)?, length];
    // Items that cannot end before a mark must fit in the
    // remaining longer loads, even if the free area elsewhere is large.
    let large = [lengths[0], lengths[1]].map(|limit| {
        problem
            .parts
            .iter()
            .filter(|p| {
                let (w, h) = if *along_x { (p.h, p.w) } else { (p.w, p.h) };
                !(w <= width && h <= limit || p.rotate && h <= width && w <= limit)
            })
            .map(|p| area(p.w, p.h))
            .sum::<u64>()
    });
    let mut beam_budget = 1_650_000;
    let needed = problem.parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let mut scratch = Vec::new();
    let mut best = Score::measure(problem, old, &mut scratch);
    if best.marks == 0 {
        return None;
    }
    let mut search = Search::new(problem.parts.len(), 220_000);
    let mut trial = Layout::default();
    let mut winner = None;
    let mut options = Vec::new();
    for _ in 0..4 {
        if best.marks == 0 || (search.budget == 0 && beam_budget == 0) {
            break;
        }
        let count = best.sheets;
        let target = best.marks - 1;
        options.clear();
        for two in (target.saturating_sub(count)..=target / 2).rev() {
            let one = target - 2 * two;
            let bins = [count - one - two, one, two];
            // A trim at or beyond a billing mark can consume its whole
            // band. No physical piece fits in the padding alone.
            if (0..3).any(|j| bins[j] > 0 && lengths[j] <= board.gap) {
                continue;
            }
            let capacity = (0..3)
                .map(|j| bins[j] as u64 * area(width, lengths[j]))
                .sum::<u64>();
            if capacity >= needed
                && two as u64 * area(width, lengths[2]) >= large[1]
                && capacity - bins[0] as u64 * area(width, lengths[0]) >= large[0]
            {
                options.push(bins);
            }
        }
        super::bounds::filter_lengths(&problem.parts, board, *along_x, lengths, &mut options);
        if options.is_empty() {
            break;
        }
        let mut hit = false;
        const SIMPLE: usize = 64;
        'trial: for index in 0..SIMPLE + super::skyline::FILM_TRIALS {
            if crate::admission::cancelled() {
                return None;
            }
            for bins in &options {
                for reverse in [false, true] {
                    // Uniform page lengths make both traversals identical.
                    // Keep the RNG sequence of the noisy trials intact.
                    if reverse && !(24..SIMPLE).contains(&index) && bins.contains(&count) {
                        continue;
                    }
                    if search.budget == 0 && index < SIMPLE {
                        continue 'trial;
                    }
                    search.limits.clear();
                    for j in 0..3 {
                        let j = if reverse { j } else { 2 - j };
                        let mut reduced = board;
                        if *along_x {
                            reduced.w = lengths[j];
                        } else {
                            reduced.h = lengths[j];
                        }
                        search.limits.extend(std::iter::repeat_n(reduced, bins[j]));
                    }
                    if index >= SIMPLE {
                        if beam_budget == 0 {
                            break 'trial;
                        }
                        let Some(alt) = super::skyline::film(
                            problem,
                            &search.limits,
                            index - SIMPLE,
                            &mut beam_budget,
                        ) else {
                            continue;
                        };
                        trial = alt;
                    } else if !search.construct(
                        &problem.parts,
                        board,
                        index,
                        false,
                        count,
                        &mut trial,
                    ) {
                        continue;
                    }
                    if trial.sheets().any(<[_]>::is_empty) {
                        continue;
                    }
                    let score = Score::measure(problem, &trial, &mut scratch);
                    if score.eligible(best, &problem.goal, false) {
                        best = score;
                        winner = Some(std::mem::take(&mut trial));
                        hit = true;
                        break 'trial;
                    }
                }
            }
        }
        if !hit {
            break;
        }
    }
    winner
}

#[test]
fn narrow_spaces_use_the_current_set_and_legal_orientations() {
    let board = Board {
        w: 100,
        h: 100,
        gap: 1,
    };
    let mut search = Search::new(2, 10_000);
    let mut out = Layout::default();
    let fixed = Part {
        w: 85,
        h: 70,
        rotate: false,
    };
    let wide = Part {
        w: 35,
        h: 20,
        rotate: true,
    };
    assert!(search.construct(&[fixed, wide], board, 0, false, 1, &mut out));
    assert_eq!(search.minimum, (20, 20));
    assert!(search
        .free
        .iter()
        .all(|r| r.width() >= 20 && r.height() >= 20));

    // Another sheet can have the same number of pieces and yet
    // require the narrow strip to the right of the first part.
    search.reset_parts(2);
    let strip = Part {
        w: 95,
        h: 15,
        rotate: true,
    };
    assert!(search.construct(&[fixed, strip], board, 0, false, 1, &mut out));
    assert_eq!(search.minimum, (15, 15));
    let last = out.placed.iter().find(|z| z.id == 1).unwrap();
    assert!(last.rotated);
    assert_eq!((last.rect.x, last.rect.right), (85, 100));
    search.reset_parts(2);
    let strip = Part {
        rotate: false,
        ..strip
    };
    assert!(search.construct(&[fixed, strip], board, 0, false, 1, &mut out));
    assert_eq!(search.minimum, (85, 15));
}

#[test]
fn repeated_orders_preserve_winners_random_stream_and_budget() {
    let board = Board {
        w: 60,
        h: 40,
        gap: 1,
    };
    for slicing in [false, true] {
        for n in [2, 7, 16, 17] {
            let p = Problem {
                parts: (0..n)
                    .map(|i| Part {
                        w: 13 + (i * 3 % 17) as u32,
                        h: 10 + (i * 5 % 9) as u32,
                        rotate: i % 2 == 0,
                    })
                    .collect(),
                board,
                transpose: false,
                source: Vec::new(),
                goal: Goal::Sheet {
                    slicing,
                    protect_lead: true,
                },
            };
            let mut plain = Search::new(n, 2_000_000);
            let mut fewer = Search::new(n, plain.budget);
            let mut a = Layout::default();
            let mut b = Layout::default();
            let mut trials = Trials::default();
            let mut emitted = std::collections::HashSet::new();
            let mut duplicates = 0;
            let signature = |limit: usize, layout: &Layout| {
                let items = layout
                    .placed
                    .iter()
                    .map(|pos| {
                        let r = pos.rect;
                        (pos.id, pos.rotated, r.x, r.y, r.right, r.bottom)
                    })
                    .collect::<Vec<_>>();
                (limit, layout.ends.clone(), items)
            };
            for index in 0..140 {
                let limit = if index < 70 { 4 } else { 1 };
                plain.max_bbox = (limit == 4).then_some(6_000);
                fewer.max_bbox = plain.max_bbox;
                let found = plain.construct(&p.parts, board, index, slicing, limit, &mut a);
                let unique = fewer.distinct(&p, index, limit, &mut b, &mut trials);
                assert_eq!(plain.budget, fewer.budget);
                assert_eq!(plain.seed, fewer.seed);
                if unique {
                    assert!(found);
                    assert_eq!(signature(limit, &a), signature(limit, &b));
                    emitted.insert(signature(limit, &b));
                } else if found {
                    duplicates += 1;
                    assert!(emitted.contains(&signature(limit, &a)));
                }
            }
            if n == 2 {
                assert!(duplicates > 0);
            }
            if n > 16 {
                assert_eq!(duplicates, 0);
            }
        }
    }
}
