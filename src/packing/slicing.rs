//! Small slicing subproblems. Join two attainable rectangles with one
//! full cut. At each multiset keep only Pareto-minimal (width, height)
//! pairs. A rectangle larger on both axes cannot improve a later join.
//! Identical copies share a state but are consumed individually on output.

use super::{area, offcuts, Board, Goal, Layout, Part, Placed, Problem, Rect};

pub(super) mod exchange;
mod pairs;
pub(super) use pairs::polish_pairs;

struct Group {
    part: Part,
    members: Vec<usize>,
    consumed: usize,
    stride: usize,
}

impl Group {
    fn new(part: Part, id: usize) -> Self {
        Self {
            part,
            members: vec![id],
            consumed: 0,
            stride: 0,
        }
    }
}

// A child refers to an immutable frontier and the chosen shape on it.
type Child = (usize, usize);

#[derive(Clone, Copy)]
enum Node {
    Part(usize, bool),
    Join { a: Child, b: Child, vertical: bool },
}

#[derive(Clone, Copy)]
struct Shape {
    w: u32,
    h: u32,
    node: Node,
}

struct Entry {
    single: Vec<Shape>,
    sheets: usize,
    split: usize,
    used: u64,
    net: u64,
}

impl Entry {
    fn empty() -> Self {
        Self {
            single: Vec::new(),
            sheets: usize::MAX / 2,
            split: 0,
            used: 0,
            net: 0,
        }
    }

    fn leaf(part: Part, group: usize, board: Board) -> Self {
        let mut entry = Self::empty();
        entry.used = area(part.w, part.h);
        entry.net = area(part.w - board.gap, part.h - board.gap);
        for rotated in [false, true] {
            if rotated && (!part.rotate || part.w == part.h) {
                continue;
            }
            let (w, h) = if rotated {
                (part.h, part.w)
            } else {
                (part.w, part.h)
            };
            if w <= board.w && h <= board.h {
                entry.insert(Shape {
                    w,
                    h,
                    node: Node::Part(group, rotated),
                });
            }
        }
        entry
    }

    fn insert(&mut self, shape: Shape) {
        // Increasing widths, strictly decreasing heights.
        let v = &mut self.single;
        let mut i = 0;
        while i < v.len() && v[i].w < shape.w {
            if v[i].h <= shape.h {
                return;
            }
            i += 1;
        }
        if i == v.len() || v[i].h < shape.h {
            if i < v.len() && v[i].w == shape.w {
                return;
            }
            v.insert(i, shape);
        } else {
            if v[i].w == shape.w && v[i].h == shape.h {
                return;
            }
            v[i] = shape;
            let mut end = i + 1;
            while end < v.len() && v[end].h >= shape.h {
                end += 1;
            }
            if end > i + 1 {
                v.drain(i + 1..end);
            }
        }
        self.sheets = 1;
    }

    // A vertical join has height max(l.h, r.h). Advancing the shorter
    // side can only add width without reducing that maximum. Advance
    // the taller side, or both on a tie. Reverse the two frontiers for
    // a horizontal join. This visits every non-dominated bounding box
    // in O(left.len() + right.len()) probes per direction.
    fn join(
        &mut self,
        table: &[Entry],
        pair: (usize, usize),
        board: Board,
        slack: u64,
        budget: &mut usize,
    ) -> Option<()> {
        *budget = budget.checked_sub(1)?;
        let (first, second) = pair;
        let left = &table[first];
        let right = &table[second];
        self.used = left.used + right.used;
        self.net = left.net + right.net;
        if left.sheets + right.sheets < self.sheets {
            self.sheets = left.sheets + right.sheets;
            self.split = first;
        }
        let capacity = self.used.saturating_add(slack);
        Self::joins(table, pair, board, budget, |shape| {
            if area(shape.w, shape.h) <= capacity {
                self.insert(shape);
            }
        })
    }

    fn joins(
        table: &[Entry],
        pair: (usize, usize),
        board: Board,
        budget: &mut usize,
        mut visit: impl FnMut(Shape),
    ) -> Option<()> {
        let (first, second) = pair;
        let (l, r) = (&table[first].single, &table[second].single);
        // Both children already fit the sheet. For a vertical join
        // only their total width can exceed the available width.
        let (mut i, mut j) = (0, 0);
        while i < l.len() && j < r.len() {
            *budget = budget.checked_sub(1)?;
            let (x, y) = (&l[i], &r[j]);
            let w = x.w + y.w;
            if w > board.w {
                break;
            }
            visit(Shape {
                w,
                h: x.h.max(y.h),
                node: Node::Join {
                    a: (first, i),
                    b: (second, j),
                    vertical: true,
                },
            });
            i += usize::from(x.h >= y.h);
            j += usize::from(y.h >= x.h);
        }
        let (mut i, mut j) = (l.len(), r.len());
        while i != 0 && j != 0 {
            *budget = budget.checked_sub(1)?;
            let (x, y) = (&l[i - 1], &r[j - 1]);
            let h = x.h + y.h;
            if h > board.h {
                break;
            }
            visit(Shape {
                w: x.w.max(y.w),
                h,
                node: Node::Join {
                    a: (first, i - 1),
                    b: (second, j - 1),
                    vertical: false,
                },
            });
            i -= usize::from(x.w >= y.w);
            j -= usize::from(y.w >= x.w);
        }
        Some(())
    }
}

fn reconstruct(
    table: &[Entry],
    groups: &mut [Group],
    child: Child,
    x: u32,
    y: u32,
    layout: &mut Layout,
) {
    let shape = table[child.0].single[child.1];
    place_shape(table, groups, shape, x, y, layout)
}

fn place_shape(
    table: &[Entry],
    groups: &mut [Group],
    shape: Shape,
    x: u32,
    y: u32,
    layout: &mut Layout,
) {
    match shape.node {
        Node::Part(group, rotated) => {
            let group = &mut groups[group];
            group.consumed += 1;
            let id = group.members[group.members.len() - group.consumed];
            layout.placed.push(Placed {
                id,
                rotated,
                rect: Rect {
                    x,
                    y,
                    right: x + shape.w,
                    bottom: y + shape.h,
                },
            });
        }
        Node::Join { a, b, vertical } => {
            let left = table[a.0].single[a.1];
            let right = table[b.0].single[b.1];
            // Keep the taller block to the left (or wider block above),
            // exposing the offcut towards the bottom right corner.
            let (dx, dy, ex, ey) = if vertical {
                if left.h >= right.h {
                    (0, 0, left.w, 0)
                } else {
                    (right.w, 0, 0, 0)
                }
            } else if left.w >= right.w {
                (0, 0, 0, left.h)
            } else {
                (0, right.h, 0, 0)
            };
            reconstruct(table, groups, a, x + dx, y + dy, layout);
            reconstruct(table, groups, b, x + ex, y + ey, layout);
        }
    }
}

fn extract(table: &[Entry], groups: &mut [Group], state: usize) -> Option<Layout> {
    let mut layout = Layout::default();
    let mut stack = vec![state];
    while let Some(state) = stack.pop() {
        let e = &table[state];
        if e.sheets == 1 {
            let (i, _) = e
                .single
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| area(s.w, s.h))?;
            reconstruct(table, groups, (state, i), 0, 0, &mut layout);
            layout.ends.push(layout.placed.len());
        } else {
            if e.split == 0 {
                return None;
            }
            stack.push(state - e.split);
            stack.push(e.split);
        }
    }
    Some(layout)
}

fn frontier(
    parts: &[Part],
    board: Board,
    cap: usize,
    slack: u64,
    budget: &mut usize,
) -> Option<(Vec<Entry>, Vec<Group>)> {
    if parts.len() > 32 {
        return None;
    }
    let mut groups = Vec::<Group>::new();
    let mut size = 1;
    for (i, &part) in parts.iter().enumerate() {
        let group = groups
            .iter_mut()
            .find(|g| g.part.w == part.w && g.part.h == part.h && g.part.rotate == part.rotate);
        if let Some(g) = group {
            size = size / (g.members.len() + 1) * (g.members.len() + 2);
            g.members.push(i);
        } else {
            groups.push(Group::new(part, i));
            size *= 2;
        }
        if size > cap {
            return None;
        }
    }
    let mut stride = 1;
    let mut table = (0..size).map(|_| Entry::empty()).collect::<Vec<_>>();
    for (index, g) in groups.iter_mut().enumerate() {
        g.stride = stride;
        table[stride] = Entry::leaf(g.part, index, board);
        stride *= g.members.len() + 1;
    }
    for state in 1..size {
        let (built, pending) = table.split_at_mut(state);
        let mut first = state;
        loop {
            // Previous sub-multiset, in mixed radix (one digit per group).
            let step = groups
                .iter()
                .find(|g| first / g.stride % (g.members.len() + 1) != 0)?
                .stride;
            first = first - step + state % step;
            if first < state - first {
                break;
            }
            pending[0].join(built, (first, state - first), board, slack, budget)?;
        }
    }
    Some((table, groups))
}

pub(super) fn solve(
    parts: &[Part],
    board: Board,
    cap: usize,
    budget: &mut usize,
) -> Option<Layout> {
    let (table, mut groups) = frontier(parts, board, cap, u64::MAX, budget)?;
    extract(&table, &mut groups, table.len() - 1)
}

// Rows are stored by increasing length, with n entries for singletons,
// n-1 for pairs, down to one entry spanning the complete order.
fn interval_index(n: usize, start: usize, len: usize) -> usize {
    (len - 1) * (2 * n + 2 - len) / 2 + start
}

// An interval table keeps only contiguous groups in a fixed order.
// It permits all parenthesizations and both directions of every full
// cut without enumerating every subset of a long order.
fn intervals(
    problem: &super::Problem,
    ordered: &[Placed],
    sheets: u64,
    budget: &mut usize,
) -> Option<(Vec<Entry>, Vec<Group>)> {
    let n = ordered.len();
    let board = problem.board;
    let used = ordered.iter().map(|p| p.rect.area()).sum::<u64>();
    let slack = (sheets * area(board.w, board.h)).checked_sub(used)?;
    let mut groups = Vec::with_capacity(n);
    let mut table = Vec::with_capacity(n * (n + 1) / 2);
    for (i, p) in ordered.iter().enumerate() {
        let part = problem.parts[p.id];
        groups.push(Group::new(part, p.id));
        table.push(Entry::leaf(part, i, board));
    }
    for length in 2..=n {
        for end in length..=n {
            let start = end - length;
            let mut item = Entry::empty();
            for mid in start + 1..end {
                let left = interval_index(n, start, mid - start);
                let right = interval_index(n, mid, end - mid);
                item.join(&table, (left, right), board, slack, budget)?;
            }
            debug_assert_eq!(interval_index(n, start, length), table.len());
            table.push(item);
        }
    }
    Some((table, groups))
}

// Try spatial orders first, then the original order and size orders.
// Coordinates are bounded to 100 m in microns, including clearance.
fn sort_sheet(sheet: &mut [Placed], order: usize) {
    sheet.sort_by_key(|p| {
        let r = p.rect;
        match order {
            0 => (r.x, r.y),
            1 => (r.y, r.x),
            2 => (r.x + r.right, r.y + r.bottom),
            3 => (r.y + r.bottom, r.x + r.right),
            4 => (r.right, r.bottom),
            5 => (r.bottom, r.right),
            6 => (0, 0),
            7 => (
                u32::MAX - r.height().max(r.width()),
                u32::MAX - r.width().min(r.height()),
            ),
            8 => (u32::MAX - r.width(), u32::MAX - r.height()),
            _ => (u32::MAX - r.height(), u32::MAX - r.width()),
        }
    });
}

#[derive(Clone, Copy)]
enum Groups {
    Multiset,
    Intervals,
}

impl Groups {
    // The complement of a sub-multiset is a digitwise difference
    // from the largest state. Ordered intervals instead split at j.
    fn splits(self, n: usize, root: usize) -> impl Iterator<Item = (usize, usize)> {
        let count = match self {
            Self::Multiset => root / 2,
            Self::Intervals => n - 1,
        };
        (1..=count).map(move |j| match self {
            Self::Multiset => (j, root - j),
            Self::Intervals => (interval_index(n, 0, j), interval_index(n, j, n - j)),
        })
    }
}

// All parts are indexed in the original problem. A window of two sheets
// may contain a non-contiguous subset. Give the small table local indices
// in canonical order, then restore the instance IDs before reconstruction.
fn frontiers<'a>(
    problem: &'a Problem<'a>,
    original: &'a Layout,
    cap: usize,
    budget: &'a mut usize,
) -> impl Iterator<Item = (Groups, Vec<Entry>, Vec<Group>)> + 'a {
    let full = if original.placed.len() == problem.parts.len() {
        frontier(&problem.parts, problem.board, cap, u64::MAX, budget)
    } else {
        let mut ids = original.placed.iter().map(|p| p.id).collect::<Vec<_>>();
        ids.sort_unstable();
        let parts = ids.iter().map(|&id| problem.parts[id]).collect::<Vec<_>>();
        frontier(&parts, problem.board, cap, u64::MAX, budget).map(|(table, mut groups)| {
            for id in groups.iter_mut().flat_map(|g| &mut g.members) {
                *id = ids[*id];
            }
            (table, groups)
        })
    };
    let orders = if full.is_some() { 0 } else { 10 };
    let mut ordered = Vec::new();
    let mut tried = Vec::<Vec<usize>>::new();
    let alternatives = (0..orders)
        .filter_map(move |order| {
            ordered.clone_from(&original.placed);
            sort_sheet(&mut ordered, order);
            if tried
                .iter()
                .any(|ids| ordered.iter().map(|p| p.id).eq(ids.iter().copied()))
            {
                return None;
            }
            tried.push(ordered.iter().map(|p| p.id).collect());
            Some(intervals(
                problem,
                &ordered,
                original.ends.len() as u64,
                budget,
            ))
        })
        .map_while(|x| x)
        .map(|(t, g)| (Groups::Intervals, t, g));
    full.into_iter()
        .map(|(t, g)| (Groups::Multiset, t, g))
        .chain(alternatives)
}

// Try every non-dominated bounding box of a small multiset. If the
// multiset would exceed the cap, explore a few ordered frontiers
// instead. Evaluate the corner offcuts of each reconstructed tree.
pub(super) fn polish(problem: &super::Problem, current: &mut Layout, budget: &mut usize) -> bool {
    let n = current.placed.len();
    if current.ends.len() != 1 || n != problem.parts.len() || !(2..=40).contains(&n) || *budget == 0
    {
        return false;
    }
    let mut scratch = Vec::new();
    let old = super::Score::measure(problem, current, &mut scratch);
    let mut best = old;
    let mut changed = false;
    let mut trial = Layout::default();
    let original = current.clone();
    let baseline = std::cell::OnceCell::new();
    for (_, table, mut groups) in frontiers(problem, &original, 256, budget) {
        let root = table.len() - 1;
        for (i, s) in table[root].single.iter().enumerate() {
            let g = problem.board.gap;
            if area(s.w - g, s.h - g) > old.bbox
                && !matches!(problem.goal, super::Goal::Film { .. })
            {
                continue;
            }
            for group in &mut groups {
                group.consumed = 0;
            }
            trial.placed.clear();
            trial.ends.clear();
            reconstruct(&table, &mut groups, (root, i), 0, 0, &mut trial);
            trial.ends.push(trial.placed.len());
            trial.align_offcuts(problem.board);
            let score = super::Score::measure(problem, &trial, &mut scratch);
            if score.eligible(old, &problem.goal, false)
                && score.rank(old) < best.rank(old)
                && problem.protect_offcuts(&original, &trial, &baseline)
            {
                best = score;
                std::mem::swap(&mut trial, current);
                changed = true;
            }
        }
    }
    changed
}

// Two trees with the same bounding box can have very different
// corner offcuts. Reconsider how the root is divided while retaining
// the compact subtrees on each side. The cross product is bounded
// independently of the table construction and shared across sheets.
pub(super) fn first_cut(
    problem: &Problem,
    old: &Layout,
    budget: &mut usize,
    checks: &mut usize,
) -> Option<Layout> {
    let cap = if matches!(problem.goal, Goal::Feed { .. }) {
        64
    } else {
        256
    };
    choose_cut(problem, old, checks, frontiers(problem, old, cap, budget))
}

// A single order is sufficient for a cheap pass on a short sheet.
// The interval table considers every binary cut tree that preserves
// the order, in both directions. No subset table or extra orders.
pub(super) fn ordered_cut(
    problem: &Problem,
    old: &Layout,
    budget: &mut usize,
    checks: &mut usize,
) -> Option<Layout> {
    let mut ordered = old.placed.clone();
    sort_sheet(&mut ordered, 7);
    let (table, groups) = intervals(problem, &ordered, 1, budget)?;
    choose_cut(
        problem,
        old,
        checks,
        std::iter::once((Groups::Intervals, table, groups)),
    )
}

fn choose_cut(
    problem: &Problem,
    old: &Layout,
    checks: &mut usize,
    choices: impl Iterator<Item = (Groups, Vec<Entry>, Vec<Group>)>,
) -> Option<Layout> {
    let n = old.placed.len();
    let board = problem.board;
    offcuts::select(problem, old, |initial, consider| {
        let mut trial = Layout {
            placed: Vec::with_capacity(n),
            ends: vec![n],
        };
        for (kind, table, mut groups) in choices {
            let root = table.len() - 1;
            if table[root].single.is_empty() {
                continue;
            }
            for (left, right) in kind.splits(n, root) {
                for (i, a) in table[left].single.iter().enumerate() {
                    for (j, b) in table[right].single.iter().enumerate() {
                        for vertical in [true, false] {
                            if *checks == 0 {
                                return;
                            }
                            *checks -= 1;
                            let (w, h) = if vertical {
                                (a.w + b.w, a.h.max(b.h))
                            } else {
                                (a.w.max(b.w), a.h + b.h)
                            };
                            let span = match problem.goal {
                                Goal::Film { along_x: true, .. } => w - board.gap,
                                Goal::Film { .. } | Goal::Feed { .. } => h - board.gap,
                                Goal::Sheet { .. } => 0,
                            };
                            if w > board.w
                                || h > board.h
                                || u64::from(span) > initial.feed
                                || area(w - board.gap, h - board.gap) > initial.bbox
                            {
                                continue;
                            }
                            for g in &mut groups {
                                g.consumed = 0;
                            }
                            let node = Node::Join {
                                a: (left, i),
                                b: (right, j),
                                vertical,
                            };
                            trial.placed.clear();
                            place_shape(
                                &table,
                                &mut groups,
                                Shape { w, h, node },
                                0,
                                0,
                                &mut trial,
                            );
                            consider(&trial);
                        }
                    }
                }
            }
        }
    })
}

mod blocks;
pub(super) use blocks::{blocks, empty_sheet, repack, two, DenseSheet};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotone_joins_match_the_cartesian_product_of_both_cut_directions() {
        let board = Board {
            w: 19,
            h: 17,
            gap: 0,
        };
        let dimensions =
            |entry: &Entry| entry.single.iter().map(|s| (s.w, s.h)).collect::<Vec<_>>();
        let mut state = 82_u32;
        for i in 0..400 {
            let mut table = [Entry::empty(), Entry::empty()];
            let mut sides = [Vec::new(), Vec::new()];
            for j in 0..2 {
                for _ in 0..(i + j) % 12 {
                    state = state.wrapping_mul(22_695_477).wrapping_add(1);
                    let w = 1 + (state >> 4) % board.w;
                    let h = 1 + (state >> 16) % board.h;
                    sides[j].push((w, h));
                    table[j].insert(Shape {
                        w,
                        h,
                        node: Node::Part(j, false),
                    });
                }
            }
            let mut all = Vec::new();
            for &(a, b) in &sides[0] {
                for &(x, y) in &sides[1] {
                    if a + x <= board.w {
                        all.push((a + x, b.max(y)));
                    }
                    if b + y <= board.h {
                        all.push((a.max(x), b + y));
                    }
                }
            }
            all.sort_unstable();
            let mut limit = u32::MAX;
            all.retain(|&(_, h)| {
                if h < limit {
                    limit = h;
                    true
                } else {
                    false
                }
            });
            let mut out = Entry::empty();
            Entry::joins(&table, (0, 1), board, &mut 1000, |s| out.insert(s)).unwrap();
            assert_eq!(dimensions(&out), all);
        }
    }
}
