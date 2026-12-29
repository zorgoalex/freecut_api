//! Build compact slicing trees and assign them to one or more
//! sheets. Grouping into blocks is heuristic.
//! The free-nesting fallback in fold may also build non-slicing groups.

mod empty;
mod fold;
mod patterns;
mod series;
pub(in crate::packing) use empty::empty_sheet;
pub(in crate::packing) use series::repack;

use super::{area, extract, reconstruct, Board, Entry, Group, Layout, Part};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    // Match an edge and its likely future partner, prefer a long
    // contact, or limit imbalances in the areas being combined.
    Partner,
    // Preserve partners for the new span and penalize an
    // unusable strip at the edge of a nearly full sheet.
    Continuation,
    LongEdge,
    // Penalize broad blocks so they stay available for a later join.
    // LocalLoss ignores any unused strip at the edge for ranking only.
    Slender,
    LocalLoss,
    Similar,
    Single,
    // Commit one broad block as the first sheet before solving the tail.
    Broad,
    // Keep the assignment to sheets open. First favor well-matched
    // areas, then try a second grouping that favors smaller blocks.
    Balanced,
    Small,
    // Preserve useful future matches on both axes.
    Aligned,
    // Rank neighbors by the mismatch of their touching edges, or
    // by the new loss and prospects for extending the joined span.
    Edge,
    Extend,
    // Ignore any waste already committed inside either child.
    Incremental,
}

// Reward joints that leave a span close to an existing side. A
// strip narrower than every remaining part cannot absorb another
// block, even with rotation, so penalize the full width of the strip.
struct Sides {
    lengths: Vec<u32>,
    minimum: u32,
}
impl Sides {
    fn new(parts: &[Part], extent: u32, swap: bool) -> Self {
        let mut lengths = Vec::with_capacity(2 * parts.len() + 1);
        lengths.push(extent);
        for p in parts {
            let (w, h) = if swap { (p.h, p.w) } else { (p.w, p.h) };
            lengths.push(w);
            if p.rotate {
                lengths.push(h);
            }
        }
        lengths.sort_unstable();
        lengths.dedup();
        Self {
            minimum: lengths[0],
            lengths,
        }
    }

    fn mismatch(&self, x: u32) -> f64 {
        let values = &self.lengths;
        let i = values.partition_point(|&y| y < x);
        // The entire sheet is a possible match.
        let mut d = values[i] - x;
        if i > 0 {
            d = d.min(x - values[i - 1]);
        }
        (d as f64 / x as f64).min(0.06)
    }
}

// For each root track its two closest matches. A close match matters
// more if either block would be left without a good alternative.
#[derive(Clone, Copy)]
struct Neighbors {
    first: (f64, usize),
    second: f64,
}

impl Neighbors {
    const EMPTY: Self = Self {
        first: (f64::INFINITY, 0),
        second: f64::INFINITY,
    };

    fn add(&mut self, cost: f64, other: usize) {
        if cost < self.first.0 {
            self.second = self.first.0;
            self.first = (cost, other);
        } else {
            self.second = self.second.min(cost);
        }
    }

    fn best(choices: &[Self], rule: Rule) -> Option<(f64, usize, usize)> {
        let mut best = None;
        for (u, a) in choices.iter().enumerate() {
            let (score, v) = a.first;
            if !score.is_finite() {
                continue;
            }
            let b = &choices[v];
            let alternative = if b.first.1 == u { b.second } else { b.first.0 };
            // Cap the bonus when no second match exists.
            let regret = (a.second.max(alternative) - score).min(0.06);
            let weight = if rule == Rule::LocalLoss { 1.0 } else { 0.65 };
            let adjusted = score - weight * regret;
            if best.is_none_or(|(old, _, _)| adjusted < old) {
                best = Some((adjusted, u.max(v), u.min(v)));
            }
        }
        best
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Single,
    Pair,
    Series,
}

enum Assignment {
    // Distinguish a failed precheck from exhausting the search budget.
    Impossible,
    Sheets(usize, Option<usize>),
    // No slicing solution. The completed table may still contain
    // the five subtrees needed for a non-slicing arrangement.
    Frontiers(Vec<usize>),
}

struct Forest {
    sides: Option<(Sides, Sides)>,
    board: Board,
    table: Vec<Entry>,
    roots: Vec<usize>,
    fixed: Option<usize>,
    // Budget for gaps between blocks, after charging the smallest
    // achievable area of each of the current block frontiers.
    remaining: u64,
    loss: Vec<u64>,
    budget: usize,
}

impl Forest {
    fn new(parts: &[Part], board: Board, remaining: u64) -> Self {
        let n = parts.len();
        let mut table = Vec::with_capacity(n * 2);
        for (i, &part) in parts.iter().enumerate() {
            table.push(Entry::leaf(part, i, board));
        }
        let mut roots = (0..n).collect::<Vec<_>>();
        roots.sort_by_key(|&i| {
            let p = parts[i];
            if p.rotate && p.w > p.h {
                (p.h, p.w)
            } else {
                (p.w, p.h)
            }
        });
        Self {
            board,
            table,
            sides: None,
            roots,
            fixed: None,
            remaining,
            loss: vec![0; n],
            budget: 350_000,
        }
    }

    fn score(
        &mut self,
        a: usize,
        b: usize,
        rule: Rule,
        slack: u64,
        trial: &mut Entry,
    ) -> Option<f64> {
        let board = self.board;
        let left = self.table[a].used;
        let right = self.table[b].used;
        let used = left + right;
        if rule == Rule::Broad {
            // Prefer a broad block spanning the short edge. Reward a
            // flush joint. Leave matching copies available on both sheets.
            trial.single.clear();
            trial.sheets = usize::MAX / 2;
            trial.join(&self.table, (a, b), board, slack, &mut self.budget)?;
            let extent = board.w.min(board.h) as f64;
            let best = trial
                .single
                .iter()
                .map(|s| {
                    let across = if board.w <= board.h { s.w } else { s.h };
                    let gap = area(s.w, s.h) - used;
                    let void = gap as f64 / used as f64;
                    void - 0.08 * (across as f64 / extent) - if gap == 0 { 0.02 } else { 0.0 }
                        + if left == right { 0.01 } else { 0.0 }
                        - 0.06 * (s.w.min(s.h) as f64 / extent)
                })
                .min_by(f64::total_cmp);
            return Some(best.unwrap_or(f64::INFINITY));
        }

        if matches!(
            rule,
            Rule::Edge
                | Rule::Extend
                | Rule::Partner
                | Rule::Continuation
                | Rule::Slender
                | Rule::LocalLoss
                | Rule::LongEdge
        ) {
            // Compare the sides actually meeting at this cut. Alternatively
            // price only *new* empty space after joining the two subtrees.
            let (x, y) = self.sides.as_ref()?;
            let loss = self.loss[a] + self.loss[b];
            let mut best = f64::INFINITY;
            Entry::joins(&self.table, (a, b), board, &mut self.budget, |shape| {
                let w = shape.w;
                let h = shape.h;
                if area(w, h) > used + slack {
                    return;
                }
                let super::Node::Join {
                    vertical,
                    a: (_, i),
                    b: (_, j),
                } = shape.node
                else {
                    return;
                };
                let l = self.table[a].single[i];
                let r = self.table[b].single[j];
                let (p, q) = if vertical { (l.h, r.h) } else { (l.w, r.w) };
                let edge = p.abs_diff(q) as f64 / p.max(q) as f64;
                let score = if rule == Rule::Edge {
                    edge
                } else {
                    let ww = if board.w - w < x.minimum { board.w } else { w };
                    let hh = if board.h - h < y.minimum { board.h } else { h };
                    let additional = (area(ww, hh) - used - loss) as f64 / used as f64;
                    let side = if vertical {
                        x.mismatch(w)
                    } else {
                        y.mismatch(h)
                    };
                    let coverage = used as f64 / area(board.w, board.h) as f64;
                    if rule == Rule::Continuation {
                        let local = (area(w, h) - used - loss) as f64 / used as f64;
                        let aspect = (w as f64 / board.w as f64 - h as f64 / board.h as f64).abs();
                        edge + additional + local + 2. * side + 0.5 * coverage - 0.1 * aspect
                    } else if rule == Rule::Partner {
                        edge + additional * 0.25 + 0.5 * side + 0.3 * coverage
                    } else if rule == Rule::Slender {
                        let span = if vertical { board.h } else { board.w };
                        let wide = p.max(q) as f64 / span as f64;
                        let aspect = w.min(h) as f64 / w.max(h) as f64;
                        edge + additional * 1.5 + side + 0.08 * wide + 0.05 * aspect
                    } else if rule == Rule::LocalLoss {
                        let local = (area(w, h) - used - loss) as f64 / used as f64;
                        edge + local * 1.5 + 0.5 * side
                    } else if rule == Rule::LongEdge {
                        let wide =
                            p.max(q) as f64 / if vertical { board.h } else { board.w } as f64;
                        edge + additional * 0.5 - wide * 0.07 + 0.35 * side
                    } else {
                        additional + 0.1 * coverage + 0.5 * side
                    }
                };
                best = best.min(score);
            })?;
            return Some(best);
        }

        if rule == Rule::Aligned {
            let (x, y) = self.sides.as_ref()?;
            let balance = left.min(right) as f64 / used as f64;
            let coverage = used as f64 / area(board.w, board.h) as f64;
            let mut best = f64::INFINITY;
            Entry::joins(&self.table, (a, b), board, &mut self.budget, |shape| {
                let w = shape.w;
                let h = shape.h;
                if area(w, h) > used + slack {
                    return;
                }
                let ww = if board.w - w < x.minimum { board.w } else { w };
                let hh = if board.h - h < y.minimum { board.h } else { h };
                let void = (area(ww, hh) - used) as f64 / used as f64;
                if void >= best {
                    return;
                }
                let a = x.mismatch(w);
                let b = y.mismatch(h);
                // Prefer matching the span of the newly joined side.
                let score = if matches!(shape.node, super::Node::Join { vertical: true, .. }) {
                    2.0 * a + b
                } else {
                    a + 2.0 * b
                };
                best = best.min(void + 0.2 * score);
            })?;
            return Some(best - 0.05 * balance + 0.1 * coverage);
        }

        // The other guides only need the minimum area. Build the
        // actual Pareto frontier once, for the winning pair.
        let mut minimum = u64::MAX;
        Entry::joins(&self.table, (a, b), board, &mut self.budget, |shape| {
            minimum = minimum.min(area(shape.w, shape.h));
        })?;
        if minimum > used + slack {
            return Some(f64::INFINITY);
        }
        let balance = left.min(right) as f64 / used as f64;
        let coverage = used as f64 / area(board.w, board.h) as f64;
        let void = (minimum - used) as f64 / used as f64;
        Some(match rule {
            Rule::Similar => {
                (minimum - used - self.loss[a] - self.loss[b]) as f64 / used as f64
                    + (0.25 - balance).max(0.0) * 0.15
            }
            Rule::Incremental => {
                (minimum - used - self.loss[a] - self.loss[b]) as f64 / used as f64
            }
            Rule::Single => void - 0.05 * coverage - if left == right { 0.02 } else { 0.0 },
            Rule::Balanced => void - 0.05 * balance,
            Rule::Small => void - 0.01 * balance + 0.1 * coverage,
            Rule::Aligned
            | Rule::Broad
            | Rule::Edge
            | Rule::Extend
            | Rule::Partner
            | Rule::Continuation
            | Rule::Slender
            | Rule::LocalLoss
            | Rule::LongEdge => unreachable!(),
        })
    }

    fn coalesce(&mut self, mut rule: Rule, count: usize, mut slack: u64) -> Option<()> {
        let capacity = area(self.board.w, self.board.h);
        // Fewer than 2n nodes, so unordered pairs fit in 2n² entries.
        // Each stored frontier remains immutable. Its scores are valid
        // until the remaining sheet or the ranking rule changes.
        let mut cache = vec![f64::NAN; self.roots.len() * self.roots.len() * 2];
        let mut trial = Entry::empty();
        let with_regret = matches!(
            rule,
            Rule::Edge
                | Rule::Extend
                | Rule::Partner
                | Rule::Slender
                | Rule::LocalLoss
                | Rule::LongEdge
                | Rule::Similar
        );
        let mut order = vec![Neighbors::EMPTY; if with_regret { self.roots.len() } else { 0 }];
        while self.roots.len() > count {
            order.fill(Neighbors::EMPTY);
            let mut best = None;
            for i in 1..self.roots.len() {
                let a = self.roots[i];
                for j in 0..i {
                    let b = self.roots[j];
                    let k = a.max(b);
                    let score = &mut cache[k * (k - 1) / 2 + a.min(b)];
                    if score.is_nan() {
                        *score = self.score(a, b, rule, slack, &mut trial)?;
                    }
                    if with_regret {
                        order[i].add(*score, j);
                        order[j].add(*score, i);
                    } else if score.is_finite() && best.is_none_or(|(old, _, _)| *score < old) {
                        best = Some((*score, i, j));
                    }
                }
            }
            if with_regret {
                best = Neighbors::best(&order[..self.roots.len()], rule);
            }
            let (_, i, j) = best?;
            let a = self.roots[i];
            let b = self.roots[j];
            let mut winner = Entry::empty();
            winner.join(&self.table, (a, b), self.board, slack, &mut self.budget)?;
            let minimum = winner.single.iter().map(|s| area(s.w, s.h)).min()?;
            let cost = minimum - winner.used;
            self.remaining = (self.remaining + self.loss[a] + self.loss[b]).checked_sub(cost)?;
            self.loss.push(cost);
            self.roots[j] = self.table.len();
            self.table.push(winner);
            self.roots.swap_remove(i);
            let block = self.roots[j];
            if rule == Rule::Broad && self.table[block].used + slack >= capacity {
                // The remainder now fits one sheet by area. Charge all
                // unused space on the fixed sheet before the next join.
                self.remaining = self.remaining.checked_sub(capacity - minimum)?;
                slack -= capacity - self.table[block].used;
                self.fixed = Some(self.roots.swap_remove(j));
                rule = Rule::Single;
                cache.fill(f64::NAN);
            }
        }
        (rule != Rule::Broad).then_some(())
    }

    // Each root on a single sheet must stay outside the whole box of
    // every other root. Those that cannot fit to either side of a box
    // must all fit in the strips above and below it, and vice versa.
    fn can_share_sheet(&self) -> bool {
        let board = self.board;
        if self.remaining > area(board.w, board.h) / 4 {
            return true;
        }
        self.roots.iter().all(|&a| {
            let cost = self.table[a].used + self.loss[a];
            self.table[a].single.iter().any(|s| {
                if area(s.w, s.h) > cost + self.remaining {
                    return false;
                }
                let mut vertical = area(board.w, board.h - s.h);
                let mut horizontal = area(board.w - s.w, board.h);
                for &b in &self.roots {
                    if a == b {
                        continue;
                    }
                    let other = &self.table[b];
                    // Widths increase and heights decrease on each frontier.
                    let (Some(first), Some(last)) = (other.single.first(), other.single.last())
                    else {
                        return false;
                    };
                    let too_wide = first.w > board.w - s.w;
                    let too_high = last.h > board.h - s.h;
                    let minimum = self.loss[b] + other.used;
                    if too_wide {
                        if too_high || vertical < minimum {
                            return false;
                        }
                        vertical -= minimum;
                    } else if too_high {
                        if horizontal < minimum {
                            return false;
                        }
                        horizontal -= minimum;
                    }
                }
                true
            })
        })
    }

    fn assign(&mut self, pair: bool) -> Option<Assignment> {
        self.subsets(if pair { Target::Pair } else { Target::Single })
    }

    fn subsets(&mut self, target: Target) -> Option<Assignment> {
        if target == Target::Single && !self.can_share_sheet() {
            // No assignment is possible. Keep the unspent budget for
            // another pair of receiving sheets in empty::transfer.
            return Some(Assignment::Impossible);
        }
        // Exponential only in the number of roots (at most eleven). A
        // subset can spend the remaining slack plus the losses already
        // charged for its own blocks. Other roots keep their allowance.
        let size = 1usize << self.roots.len();
        let mut index = vec![0usize; size];
        let mut minima = vec![0u64; size];
        let mut active = vec![false; size];
        let capacity = area(self.board.w, self.board.h);
        // Every other root stays outside the whole bounding box of
        // this subtree. If the unused width is less than the narrowest
        // attainable root, no other root can share its rows. The same
        // holds for height. Charge both strips by extending the box,
        // so the common corner is counted only once.
        let board = self.board;
        let width = self
            .roots
            .iter()
            .filter_map(|&i| self.table[i].single.first().map(|s| s.w))
            .min()?;
        let height = self
            .roots
            .iter()
            .filter_map(|&i| self.table[i].single.last().map(|s| s.h))
            .min()?;
        let cost = |w: u32, h: u32| {
            // With several sheet lengths, the strip up to the edge of
            // the longest sheet may lie outside the actual sheet.
            if target == Target::Series {
                return area(w, h);
            }
            let used_w = if board.w - w < width { board.w } else { w };
            let used_h = if board.h - h < height { board.h } else { h };
            area(used_w, used_h)
        };
        self.table.reserve(size);
        for state in 1usize..size {
            let root = self.roots[state.trailing_zeros() as usize];
            let rest = state & (state - 1);
            let min = minima[rest] + self.loss[root];
            minima[state] = min;
            if rest == 0 {
                index[state] = root;
                active[state] = !self.table[root].single.is_empty();
            } else {
                let mut entry = Entry::empty();
                entry.used = self.table[index[rest]].used + self.table[root].used;
                if min + entry.used <= capacity {
                    // Charge each unordered split once. Empty frontiers
                    // need no traversal of the larger entry table.
                    let visits = (1usize << (state.count_ones() - 1)) - 1;
                    self.budget = self.budget.checked_sub(visits)?;
                    let maximum = self.remaining + min + entry.used;
                    let mut first = rest;
                    while first > state - first {
                        let second = state - first;
                        if active[first] & active[second] {
                            Entry::joins(
                                &self.table,
                                (index[first], index[second]),
                                self.board,
                                &mut self.budget,
                                |shape| {
                                    if cost(shape.w, shape.h) <= maximum {
                                        entry.insert(shape);
                                    }
                                },
                            )?;
                        }
                        first = (first - 1) & state;
                    }
                }
                index[state] = self.table.len();
                active[state] = !entry.single.is_empty();
                self.table.push(entry);
            }
            // Only the second half of the masks has an already solved
            // complementary mask. Neither sheet may be empty.
            if target == Target::Pair
                && state >= size / 2
                && state < size - 1
                && active[size - 1 - state]
                && active[state]
            {
                return Some(Assignment::Sheets(
                    index[size - state - 1],
                    Some(index[state]),
                ));
            }
        }
        let top = index[size - 1];
        Some(if target == Target::Single && active[size - 1] {
            Assignment::Sheets(top, self.fixed)
        } else {
            Assignment::Frontiers(index)
        })
    }
}

fn pack(parts: &[Part], board: Board, rule: Rule) -> Option<Layout> {
    let target = if rule == Rule::Single { 1 } else { 2 };
    let limit = if rule == Rule::Balanced { 9 } else { 10 };
    pack_roots(parts, board, rule, limit, target)
}

fn pack_roots(
    parts: &[Part],
    board: Board,
    rule: Rule,
    limit: usize,
    target: u64,
) -> Option<Layout> {
    let capacity = area(board.w, board.h);
    let used = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let slack = (capacity * target).checked_sub(used)?;
    // The broad rule expects two nearly full sheets. Leaving the
    // partition open works with looser matches as well.
    let pair = rule != Rule::Broad && target == 2;
    if rule == Rule::Broad && slack * 10 > capacity || pair && slack * 3 > capacity {
        return None;
    }
    let mut forest = Forest::new(parts, board, slack);
    if matches!(
        rule,
        Rule::Aligned
            | Rule::Edge
            | Rule::Extend
            | Rule::Partner
            | Rule::Continuation
            | Rule::Slender
            | Rule::LocalLoss
            | Rule::LongEdge
    ) {
        forest.sides = Some((
            Sides::new(parts, board.w, false),
            Sides::new(parts, board.h, true),
        ));
    }
    forest.coalesce(rule, limit, slack)?;
    let assignment = forest.assign(pair)?;
    unpack(parts, &forest, assignment)
}

fn unpack(parts: &[Part], forest: &Forest, assignment: Assignment) -> Option<Layout> {
    let Assignment::Sheets(a, b) = assignment else {
        return None;
    };
    let table = &forest.table;
    let mut groups = parts
        .iter()
        .enumerate()
        .map(|(i, &p)| Group::new(p, i))
        .collect::<Vec<_>>();
    let mut layout = extract(table, &mut groups, a)?;
    if let Some(head) = b {
        let cut = table[head]
            .single
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| area(s.w, s.h))?
            .0;
        reconstruct(table, &mut groups, (head, cut), 0, 0, &mut layout);
        layout.ends.push(layout.placed.len());
    }
    Some(layout)
}

pub(in crate::packing) fn blocks(parts: &[Part], board: Board, target: usize) -> Option<Layout> {
    if !(10..=32).contains(&parts.len()) || !matches!(target, 1 | 2) {
        return None;
    }
    pack(
        parts,
        board,
        if target == 1 {
            Rule::Single
        } else {
            Rule::Broad
        },
    )
}

// Join a few compatible pieces first. With eight roots the assignment
// search is cheap enough to try before placement on very dense jobs.
// Run both stages at most once, even when repairing a single sheet.
pub(in crate::packing) struct DenseSheet<'a> {
    parts: &'a [Part],
    board: Board,
    slicing: bool,
    extended: bool,
    reducing: bool,
    quick_first: bool,
    deep_first: bool,
    slack: u64,
}

impl<'a> DenseSheet<'a> {
    pub(in crate::packing) fn new(
        parts: &'a [Part],
        board: Board,
        slicing: bool,
        extended: bool,
        reducing: bool,
    ) -> Option<Self> {
        if !(5..=fold::MAX_PARTS).contains(&parts.len())
            || (slicing && !(10..=32).contains(&parts.len()))
        {
            return None;
        }
        let capacity = area(board.w, board.h);
        let used = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
        let slack = capacity.checked_sub(used)?;
        if slack * 5 > capacity || (parts.len() > 38 && (slack != 0 || !reducing)) {
            return None;
        }
        // Try eight blocks first for an almost perfect tiling. For the
        // saw on higher quality tiers, also avoid an expensive contour
        // search when blocks can already fill at least 90% of the sheet.
        let deep_first = reducing && extended && slicing && slack * 10 <= capacity;
        let quick_first = deep_first || reducing && slack * 40 <= capacity;
        Some(Self {
            parts,
            board,
            slicing,
            extended,
            reducing,
            quick_first,
            deep_first,
            slack,
        })
    }

    pub(in crate::packing) fn search(&self, early: bool) -> Option<Layout> {
        let join = |rule, roots| pack_roots(self.parts, self.board, rule, roots, 1);

        let capacity = area(self.board.w, self.board.h);
        let first = self.reducing && self.slack * 20 <= capacity;
        // A close edge match often saves a wider search on a sheet
        // with under 5% slack. Try larger gaps after the cheap rules.
        if early == first && (10..=38).contains(&self.parts.len()) {
            if let Some(tree) = join(Rule::Partner, 6) {
                return Some(tree);
            }
        }
        if !self.slicing && self.reducing && early == first && self.slack * 10 <= capacity {
            if let Some(tree) = fold::find(self.parts, self.board, self.slack) {
                return Some(tree);
            }
        }
        if !(10..=32).contains(&self.parts.len()) {
            return None;
        }
        if early == self.quick_first {
            for rule in [Rule::Aligned, Rule::Edge, Rule::Extend] {
                if let Some(tree) = join(rule, 8) {
                    return Some(tree);
                }
            }
        }
        if early != self.deep_first {
            return None;
        }
        if let Some(tree) = join(Rule::LongEdge, 6).or_else(|| join(Rule::Similar, 8)) {
            return Some(tree);
        }
        if self.slicing {
            if let Some(tree) = join(Rule::Small, 7).or_else(|| join(Rule::Balanced, 9)) {
                return Some(tree);
            }
        }
        if let Some(tree) = join(Rule::Small, 9).or_else(|| join(Rule::Aligned, 9)) {
            return Some(tree);
        }
        // Preserve the original order of cheap attempts. The extra
        // trees are only useful when trying to remove a sheet and
        // some, but not much, area is available for mismatches.
        if self.reducing && self.slack != 0 {
            if let Some(tree) = join(Rule::Slender, 8)
                .or_else(|| join(Rule::LocalLoss, 8))
                .or_else(|| join(Rule::Continuation, 8))
            {
                return Some(tree);
            }
        }
        if !self.extended {
            return None;
        }
        if let Some(tree) = join(Rule::Aligned, 10).or_else(|| join(Rule::Incremental, 10)) {
            return Some(tree);
        }
        // Repeated shapes can make the complete quantity table small.
        // On one sheet no subtree can waste more than the total slack.
        let (table, mut groups) =
            super::frontier(self.parts, self.board, 2048, self.slack, &mut 2_500_000)?;
        let top = table.len() - 1;
        if table[top].single.is_empty() {
            return None;
        }
        extract(&table, &mut groups, top)
    }
}

pub(in crate::packing) fn two(parts: &[Part], board: Board, retry: bool) -> Option<Layout> {
    if !(9..=52).contains(&parts.len()) || (retry && parts.len() <= 9) {
        return None;
    }
    if retry {
        return pack(parts, board, Rule::Small);
    }
    pack(parts, board, Rule::Balanced).or_else(|| {
        let capacity = area(board.w, board.h);
        let used = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
        if parts.len() <= 9 || used > 2 * capacity || used * 3 < 5 * capacity {
            return None;
        }
        repeat(parts, board)
            .or_else(|| pack_roots(parts, board, Rule::Aligned, 9, 2))
            .or_else(|| pack_roots(parts, board, Rule::Extend, 9, 2))
    })
}

// If all orders repeat, look for a cut pattern for one batch first.
// Sort by admissible shape, keeping the copy indices for reconstruction.
fn repeat(parts: &[Part], board: Board) -> Option<Layout> {
    let n = parts.len();
    if !n.is_multiple_of(2) {
        return None;
    }
    let shape = |i: usize| {
        let p = parts[i];
        if p.rotate {
            (p.w.min(p.h), p.w.max(p.h), true)
        } else {
            (p.w, p.h, false)
        }
    };
    let mut ids = (0..n).collect::<Vec<_>>();
    ids.sort_unstable_by_key(|&i| shape(i));
    if ids.chunks_exact(2).any(|p| shape(p[0]) != shape(p[1])) {
        return None;
    }
    let batch = ids.chunks_exact(2).map(|p| parts[p[0]]).collect::<Vec<_>>();
    let mut out = pack_roots(&batch, board, Rule::Aligned, 8, 1)
        .or_else(|| pack_roots(&batch, board, Rule::Small, 8, 1))?;
    out.placed.extend_from_within(..);
    // A pair may have its dimensions reversed only when both parts
    // allow a turn. Emit the orientation relative to its own input.
    for (j, p) in out.placed.iter_mut().enumerate() {
        let a = ids[p.id * 2];
        let b = ids[p.id * 2 + usize::from(j >= n / 2)];
        p.id = b;
        p.rotated ^= parts[a].w != parts[b].w;
    }
    out.ends.push(n);
    Some(out)
}

#[test]
fn repeated_cut_trees_remap_each_copy_in_its_own_orientation() {
    // The second copy of this strip is supplied already turned.
    let board = Board {
        w: 60,
        h: 140,
        gap: 5,
    };
    let mut parts = [Part {
        w: 60,
        h: 20,
        rotate: false,
    }; 14];
    parts[0].rotate = true;
    parts[13] = Part {
        w: 20,
        h: 60,
        rotate: true,
    };
    let layout = repeat(&parts, board).unwrap();
    assert_eq!(layout.ends, [7, 14]);
    let mut seen = [false; 14];
    for p in &layout.placed {
        assert!(!std::mem::replace(&mut seen[p.id], true));
        assert_eq!(p.rotated, p.id == 13);
        assert_eq!((p.rect.width(), p.rect.height()), (60, 20));
    }
    parts[13].rotate = false;
    assert!(repeat(&parts, board).is_none());
}

#[test]
fn a_strip_narrower_than_any_root_is_charged_once() {
    // Two 48 x 50 blocks can form a 96 x 50 block with an unusable
    // 4 x 50 margin. When the third block fills 52 x 100 there is no
    // room for that loss, but the 48 x 100 alternative still works.
    // With only 50 x 100 the margin equals the entire waste budget.
    let board = Board {
        w: 100,
        h: 100,
        gap: 2,
    };
    let small = Part {
        w: 48,
        h: 50,
        rotate: false,
    };
    for width in [52, 50] {
        let parts = [
            small,
            small,
            Part {
                w: width,
                h: 100,
                rotate: false,
            },
        ];
        let mut forest = Forest::new(&parts, board, area(52 - width, 100));
        let assignment = forest.assign(false).unwrap();
        let row = forest.table.iter().find(|r| r.used == 4800).unwrap();
        assert!(row.single.iter().any(|s| (s.w, s.h) == (48, 100)));
        assert_eq!(
            row.single.iter().any(|s| (s.w, s.h) == (96, 50)),
            width == 50
        );
        let full = unpack(&parts, &forest, assignment).unwrap();
        assert_eq!(full.ends, [3]);
        assert!(full
            .placed
            .iter()
            .all(|p| p.rect.right <= 100 && p.rect.bottom <= 100));
    }
}

#[test]
fn matching_subtrees_can_close_a_sheet_with_mixed_rotation_locks() {
    // Two feasible dissections, with dimensions in half millimetres.
    // The second uses an 80 mm clearance. Only the marked pieces turn.
    let solve = |raw: &[(u32, u32, bool)], board: Board, rule| {
        let parts = raw
            .iter()
            .map(|&(w, h, rotate)| Part {
                w: w + board.gap,
                h: h + board.gap,
                rotate,
            })
            .collect::<Vec<_>>();
        let solution = pack_roots(&parts, board, rule, 8, 1).unwrap();
        assert_eq!(solution.ends, [raw.len()]);
        let mut seen = vec![false; raw.len()];
        for (i, p) in solution.placed.iter().enumerate() {
            let part = parts[p.id];
            assert!(!std::mem::replace(&mut seen[p.id], true));
            assert!(!p.rotated || part.rotate);
            let r = p.rect;
            let expected = if p.rotated {
                (part.h, part.w)
            } else {
                (part.w, part.h)
            };
            assert_eq!((r.width(), r.height()), expected);
            assert!(r.right <= board.w && r.bottom <= board.h);
            for q in &solution.placed[..i] {
                let t = q.rect;
                assert!(r.right <= t.x || t.right <= r.x || r.bottom <= t.y || t.bottom <= r.y);
            }
        }
        assert!(seen.iter().all(|&b| b));
    };
    solve(
        &[
            (702, 1105, false),
            (1322, 405, true),
            (594, 1332, false),
            (1221, 725, false),
            (849, 850, true),
            (611, 1227, true),
            (547, 1927, true),
            (555, 1321, true),
            (817, 300, true),
            (1115, 302, false),
            (886, 1114, true),
            (2790, 462, false),
            (1098, 692, false),
            (683, 1651, true),
            (1099, 508, true),
            (666, 1098, true),
        ],
        Board {
            w: 2800,
            h: 4480,
            gap: 0,
        },
        Rule::Slender,
    );
    solve(
        &[
            (417, 1783, false),
            (1174, 407, true),
            (1760, 348, false),
            (1279, 399, false),
            (556, 817, false),
            (404, 467, true),
            (416, 509, true),
            (1231, 504, true),
            (1790, 176, true),
            (464, 429, true),
            (1760, 281, true),
            (1240, 419, false),
            (1172, 950, true),
            (1798, 303, true),
            (535, 561, true),
        ],
        Board {
            w: 2080,
            h: 5800,
            gap: 160,
        },
        Rule::LocalLoss,
    );
}

#[test]
fn strips_outside_a_root_must_hold_all_forced_neighbors() {
    let board = Board {
        w: 100,
        h: 100,
        gap: 1,
    };
    let part = |w, h| Part {
        w,
        h,
        rotate: false,
    };
    let possible = |parts: &[Part]| {
        let used = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
        Forest::new(parts, board, 10_000 - used).can_share_sheet()
    };
    // Each of the two small pieces fits above the large piece alone,
    // but their combined area exceeds the entire remaining strip.
    assert!(!possible(&[part(80, 60), part(70, 30), part(70, 30)]));
    assert!(!possible(&[part(60, 80), part(30, 70), part(30, 70)]));
    assert!(possible(&[part(80, 60), part(70, 20), part(70, 20)]));
    let mut parts = [part(61, 80), part(80, 38)];
    assert!(!possible(&parts));
    parts[1].rotate = true;
    assert!(possible(&parts));
}
