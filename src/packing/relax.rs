//! When the rectangular trials miss the next film mark, allow two
//! corners to approach along a circle. Work in physical micrometres
//! along the film axis. Only a zero-conflict state is eligible.

use super::{Goal, Layout, Placed, Problem, Rect};
use std::cmp::Reverse;

const MAX: usize = 20;

#[derive(Clone, Copy, Default)]
struct Pose {
    load: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Pose {
    fn flip(self) -> Self {
        Self {
            x: self.y,
            y: self.x,
            w: self.h,
            h: self.w,
            ..self
        }
    }
    fn dx(self, b: Self) -> i32 {
        (self.x - b.x - b.w).max(b.x - self.x - self.w)
    }
}

#[derive(Clone, Copy)]
struct Shape {
    id: usize,
    w: i32,
    h: i32,
    turn: bool,
}

// Signed distances are negative where projections overlap. Decide
// feasibility with integers. The float ranks infeasible positions only.
fn loss(dx: i32, dy: i32, g: i32) -> f64 {
    if dx.max(dy) >= g {
        return 0.;
    }
    if dx.min(dy) <= 0 {
        return f64::from(g - dx.max(dy));
    }
    let d = i64::from(dx).pow(2) + i64::from(dy).pow(2);
    if d >= i64::from(g).pow(2) {
        0.
    } else {
        (f64::from(g) - (d as f64).sqrt()).max(f64::EPSILON)
    }
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (((self.0 >> 32) * n as u64) >> 32) as usize
    }
    fn shuffle(&mut self, order: &mut [usize]) {
        for i in (1..order.len()).rev() {
            order.swap(i, self.below(i + 1));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Initial,
    Release,
    Rotate,
}

struct Work<'a> {
    width: i32,
    limits: &'a [i32],
    gap: i32,
    shapes: &'a [Shape],
    poses: Vec<Pose>,
    weights: Vec<[f64; MAX]>,
    rng: Rng,
    budget: &'a mut usize,
}

#[derive(Default)]
struct Choice {
    at: Pose,
    cost: f64,
    ties: usize,
}

impl Work<'_> {
    fn penalty(&self, a: Pose, b: Pose) -> f64 {
        if a.load != b.load {
            0.
        } else {
            loss(a.dx(b), a.flip().dx(b.flip()), self.gap)
        }
    }

    // Try the edges on one axis. A horizontal gap dx fixes the least
    // necessary separation in Y to ceil(sqrt(gap^2 - dx^2)).
    fn scan(&mut self, id: usize, mut a: Pose, flip: bool, choice: &mut Choice) -> Option<()> {
        let mut width = self.width;
        let mut height = self.limits[a.load];
        if flip {
            std::mem::swap(&mut width, &mut height);
            a = a.flip();
        }
        let end = width - a.w;
        let top = height - a.h;
        if end < 0 || top < 0 {
            return Some(());
        }
        let mut points = [0; 2 * MAX + 2];
        points[1] = end;
        let mut len = 2;
        let g = self.gap;
        for (i, &other) in self.poses.iter().enumerate() {
            if i == id || other.load != a.load {
                continue;
            }
            let b = if flip { other.flip() } else { other };
            for x in [b.x - a.w - g, b.x + b.w + g] {
                if 0 < x && x < end {
                    points[len] = x;
                    len += 1;
                }
            }
        }
        points[..len].sort_unstable();
        let mut previous = -1;
        for &x in &points[..len] {
            if x == previous {
                continue;
            }
            previous = x;
            a.x = x;
            let mut active = [(0, 0, 0, 0, 0.); MAX];
            let mut n = 0;
            for (i, &other) in self.poses.iter().enumerate() {
                if i == id || other.load != a.load {
                    continue;
                }
                let b = if flip { other.flip() } else { other };
                let dx = a.dx(b);
                if dx >= g {
                    continue;
                }
                let sep = super::offcuts::stop_at(g as u32, (g - dx) as u32, g as u32) as i32;
                active[n] = (b.y, b.y + b.h, dx, sep, self.weights[id][i]);
                n += 1;
            }
            let active = &active[..n];
            let positions = [0, top].into_iter().chain(
                active
                    .iter()
                    .flat_map(|&(y, z, _, sep, _)| [y - sep - a.h, z + sep])
                    .filter(|&y| y > 0 && y < top),
            );
            'trial: for y in positions {
                *self.budget = self.budget.checked_sub(n + 1)?;
                let mut cost = 0.;
                for &(lo, hi, dx, sep, price) in active {
                    let dy = (y - hi).max(lo - y - a.h);
                    if dy < sep {
                        cost += price * loss(dx, dy, g);
                        if cost > choice.cost + 1e-7 {
                            continue 'trial;
                        }
                    }
                }
                if cost < choice.cost - 1e-7 {
                    choice.cost = cost;
                    choice.ties = 0;
                }
                choice.ties += 1;
                if self.rng.below(choice.ties) == 0 {
                    a.y = y;
                    choice.at = if flip { a.flip() } else { a };
                }
            }
            if choice.cost == 0. {
                break;
            }
        }
        Some(())
    }

    fn relocate(&mut self, id: usize, force: bool) -> Option<()> {
        let mut best = Choice {
            cost: f64::INFINITY,
            ..Choice::default()
        };
        if !force {
            let at = self.poses[id];
            let cost = self
                .poses
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != id)
                .map(|(j, &b)| self.penalty(at, b) * self.weights[id][j])
                .sum::<f64>();
            if cost == 0. {
                return Some(());
            }
            best = Choice { at, cost, ties: 1 };
        }
        let count = self.limits.len();
        let first = self.rng.below(count);
        let p = self.shapes[id];
        let turn = p.turn && self.rng.below(2) > 0;
        'load: for i in 0..count {
            let load = (first + i) % count;
            for t in 0..=usize::from(p.turn) {
                let a = Pose {
                    load,
                    w: p.w,
                    h: p.h,
                    ..Pose::default()
                };
                let a = if turn != (t > 0) { a.flip() } else { a };
                let flip = self.rng.below(2) > 0;
                self.scan(id, a, flip, &mut best)?;
                if best.cost == 0. {
                    break 'load;
                }
            }
        }
        if best.ties == 0 {
            return None;
        }
        self.poses[id] = best.at;
        Some(())
    }

    fn perturb(&mut self, id: usize) -> Option<()> {
        let count = self.limits.len();
        let start = self.rng.below(count);
        let p = self.shapes[id];
        let mut a = Pose {
            w: p.w,
            h: p.h,
            ..Pose::default()
        };
        if p.turn && self.rng.below(2) > 0 {
            a = a.flip();
        }
        for i in 0..count {
            let j = (start + i) % count;
            let h = self.limits[j];
            if (a.w > self.width || a.h > h) && p.turn {
                a = a.flip();
            }
            if a.w <= self.width && a.h <= h {
                a.load = j;
                a.x = self.rng.below((self.width - a.w + 1) as usize) as i32;
                a.y = self.rng.below((h - a.h + 1) as usize) as i32;
                self.poses[id] = a;
                return Some(());
            }
        }
        None
    }

    // Repeated conflicts become progressively more expensive. Compare
    // successive solutions by their raw loss, independent of weights.
    fn evaluate(&mut self, price: bool) -> f64 {
        let n = self.poses.len();
        let mut worst = 0f64;
        let mut sum = 0.;
        for i in 1..n {
            for j in 0..i {
                let q = self.penalty(self.poses[i], self.poses[j]);
                worst = worst.max(q);
                sum += q;
            }
        }
        if price && worst > 0. {
            for i in 1..n {
                for j in 0..i {
                    let q = self.penalty(self.poses[i], self.poses[j]);
                    let old = self.weights[i][j];
                    let v = if q > 0. {
                        (old * (1.11 + 0.42 * q / worst)).min(1e5)
                    } else {
                        (old * 0.97).max(1.)
                    };
                    self.weights[i][j] = v;
                    self.weights[j][i] = v;
                }
            }
        }
        sum
    }

    // When every orientation is fixed, a single blocked piece can keep
    // returning to the same position. Free several positions together,
    // including one participating in a conflict, before reinserting.
    fn release(&mut self, order: &[usize]) -> Option<()> {
        let conflict = order.iter().copied().find(|&i| {
            self.poses
                .iter()
                .enumerate()
                .any(|(j, &other)| i != j && self.penalty(self.poses[i], other) > 0.)
        })?;
        let mut group = [conflict; 6];
        let size = (2 + self.rng.below(5)).min(order.len());
        let group = &mut group[..size];
        for (slot, &id) in group[1..]
            .iter_mut()
            .zip(order.iter().filter(|&&id| id != conflict))
        {
            *slot = id;
        }
        self.rng.shuffle(group);
        for &i in group.iter() {
            self.poses[i].load = usize::MAX;
        }
        for &i in group.iter() {
            self.relocate(i, true)?;
        }
        Some(())
    }

    fn search(&mut self, phase: Phase) -> Option<()> {
        let (stale, rebuild) = match phase {
            Phase::Rotate => (12, 8),
            Phase::Initial | Phase::Release => (24, 4),
        };
        let n = self.poses.len();
        let mut best = self.poses.clone();
        let mut low = f64::INFINITY;
        let mut order = (0..n).collect::<Vec<_>>();
        let mut age = 0;
        let mut cycle = 0usize;
        for step in 0..3_000 {
            if step % 32 == 0 && crate::admission::cancelled() {
                return None;
            }
            // End unlikely attempts early to leave probes for the next
            // combination of short and full loads.
            if step >= 192 && low > f64::from(self.gap) * 0.6 {
                break;
            }
            if step >= 512 && low > f64::from(self.gap) * 0.33 {
                break;
            }
            if age == 0 {
                // Periodically restart from scratch. Between restarts
                // perturb just a few of the best positions.
                self.weights.fill([1.; MAX]);
                self.rng.shuffle(&mut order);
                if cycle.is_multiple_of(rebuild) {
                    self.poses.fill(Pose {
                        load: usize::MAX,
                        ..Pose::default()
                    });
                    if cycle.is_multiple_of(2 * rebuild) {
                        order.sort_by_key(|&i| {
                            let a = self.shapes[i];
                            Reverse(i64::from(a.w) * i64::from(a.h))
                        });
                    }
                    for &i in &order {
                        self.relocate(i, true)?;
                    }
                } else {
                    self.poses.clone_from(&best);
                    if phase == Phase::Release && low <= f64::from(self.gap) * 0.20 {
                        self.release(&order)?;
                    } else {
                        let count = 1 + self.rng.below(1 + n / 4);
                        for &i in &order[..count] {
                            self.perturb(i)?;
                        }
                    }
                }
                cycle += 1;
                let score = self.evaluate(false);
                if score == 0. {
                    return Some(());
                }
                if score < low {
                    best.clone_from(&self.poses);
                    low = score;
                }
            }
            self.rng.shuffle(&mut order);
            for &i in &order {
                self.relocate(i, false)?;
            }
            let score = self.evaluate(true);
            if score == 0. {
                return Some(());
            }
            if score < low {
                low = score;
                best.clone_from(&self.poses);
                age = 1;
            } else {
                age = (age + 1) % stale;
            }
        }
        None
    }
}

fn attempt(p: &Problem, capacity: [u32; 3], options: &[[usize; 3]], retry: bool) -> Option<Layout> {
    let Goal::Film { along_x, .. } = p.goal else {
        return None;
    };
    let n = p.parts.len();
    let gap = p.board.gap;
    let count = options.first()?.iter().sum::<usize>();
    debug_assert!(gap > 0 && n <= MAX && count != 0);
    let width = (if along_x { p.board.h } else { p.board.w }) - gap;
    let full = capacity[2] - gap;
    let mut shapes = Vec::with_capacity(n);
    for (id, a) in p.parts.iter().enumerate() {
        let (w, h) = if along_x {
            (a.h - gap, a.w - gap)
        } else {
            (a.w - gap, a.h - gap)
        };
        let normal = w <= width && h <= full;
        let reverse = a.rotate && h <= width && w <= full && w != h;
        if !normal && !reverse {
            return None;
        }
        let (w, h) = if !normal || reverse && w > h {
            (h, w)
        } else {
            (w, h)
        };
        shapes.push(Shape {
            id,
            w: w as i32,
            h: h as i32,
            turn: normal && reverse,
        });
    }
    shapes.sort_by_key(|s| Reverse((i64::from(s.w) * i64::from(s.h), s.w, s.h, s.turn)));
    let (phase, seed, mut budget) = if !retry {
        (Phase::Initial, 1, 1_750_000)
    } else if shapes.iter().any(|s| s.turn) {
        (Phase::Rotate, 3, 2_700_000)
    } else {
        (Phase::Release, 1, 1_150_000)
    };
    for bins in options {
        if crate::admission::cancelled() {
            return None;
        }
        let mut limits = Vec::with_capacity(count);
        for j in (0..3).rev() {
            limits.extend(std::iter::repeat_n((capacity[j] - gap) as i32, bins[j]));
        }
        let mut work = Work {
            width: width as i32,
            limits: &limits,
            gap: gap as i32,
            shapes: &shapes,
            poses: vec![Pose::default(); n],
            weights: vec![[1.; MAX]; n],
            rng: Rng(seed),
            budget: &mut budget,
        };
        if work.search(phase).is_none() {
            continue;
        }
        let mut out = Layout::default();
        for load in 0..count {
            let before = out.placed.len();
            for (shape, &pos) in shapes.iter().zip(&work.poses) {
                if pos.load != load {
                    continue;
                }
                let a = if along_x { pos.flip() } else { pos };
                let id = shape.id;
                let rect = Rect {
                    x: a.x as u32,
                    y: a.y as u32,
                    right: (a.x + a.w) as u32 + gap,
                    bottom: (a.y + a.h) as u32 + gap,
                };
                out.placed.push(Placed {
                    id,
                    rotated: rect.width() != p.parts[id].w,
                    rect,
                });
            }
            if out.placed.len() > before {
                out.ends.push(out.placed.len());
            }
        }
        return Some(out);
    }
    None
}

// The regular searches already tried shortening the occupied strip.
// Try the next cheaper combination of marks after all compaction.
// Restrict this more expensive neighbourhood to near misses.
pub(super) fn improve(p: &Problem, current: &Layout) -> Option<Layout> {
    for_mark(p, current, false)
}

pub(super) fn retry(p: &Problem, current: &Layout) -> Option<Layout> {
    // Reserve the second pass for larger jobs with a choice of loads
    // and at least four pieces per load on average.
    if current.ends.len() < 3 || p.parts.len() < 4 * current.ends.len() {
        return None;
    }
    for_mark(p, current, true)
}

fn for_mark(p: &Problem, current: &Layout, retry: bool) -> Option<Layout> {
    let Goal::Film { meter, along_x } = &p.goal else {
        return None;
    };
    let board = p.board;
    let gap = board.gap;
    let n = p.parts.len();
    let count = current.ends.len();
    if gap == 0 || !(4..=MAX).contains(&n) || !(2..=6).contains(&count) || n != current.placed.len()
    {
        return None;
    }
    let best = super::Score::measure(p, current, &mut Vec::new());
    let target = best.marks.checked_sub(1)?;
    let (width, length) = if *along_x {
        (board.h, board.w)
    } else {
        (board.w, board.h)
    };
    let [a, b] = meter.lengths_before_marks();
    let cap = |v| super::units(v).map(|d| length.min(d + gap));
    let lengths = [cap(a)?, cap(b)?, length];
    // Use a lower estimate of the area of each rounded rectangle.
    // Four corners of radius g/2 save (1 - pi/4)*g^2 < g^2/4.
    let saving = super::area(gap, gap) / 4;
    let needed = p
        .parts
        .iter()
        .map(|a| super::area(a.w, a.h) - saving)
        .sum::<u64>();
    let mut options = Vec::new();
    for two in (target.saturating_sub(count)..=target / 2).rev() {
        let one = target - 2 * two;
        let bins = [count - one - two, one, two];
        let feed = (0..3)
            .map(|j| bins[j] as u64 * u64::from(lengths[j] - gap))
            .sum::<u64>();
        let margin = if retry { 4 } else { 2 };
        if feed.abs_diff(best.feed) > u64::from(gap) * margin {
            continue;
        }
        let room = (0..3)
            .map(|j| bins[j] as u64 * super::area(width, lengths[j]))
            .sum::<u64>();
        if room >= needed {
            options.push(bins);
        }
    }
    if options.is_empty() {
        return None;
    }
    // For a diagonal, at least one of the two separations is >= g/sqrt(2).
    // Only use the smaller rectangular buffers for this rejection filter.
    let thin = (super::area(gap, gap) / 2).isqrt() as u32;
    let trim = gap - thin;
    let parts = p
        .parts
        .iter()
        .map(|a| super::Part {
            w: a.w - trim,
            h: a.h - trim,
            rotate: a.rotate,
        })
        .collect::<Vec<_>>();
    let reduced = super::Board {
        w: board.w - trim,
        h: board.h - trim,
        gap: thin,
    };
    super::bounds::filter_lengths(
        &parts,
        reduced,
        *along_x,
        lengths.map(|v| v - trim),
        &mut options,
    );
    if retry {
        // Prefer a more even split of the same number of paid marks.
        options.reverse();
    }
    let mut candidate = attempt(p, lengths, &options, retry)?;
    let mut previous = 0;
    for &end in &candidate.ends {
        let n = end - previous;
        if n > 1 {
            let mut row = Layout {
                placed: candidate.placed[previous..end].to_vec(),
                ends: vec![n],
            };
            row.compact_sheet(p);
            if let Some(shorter) = super::rounded::rows::cheaper(p, &row, &mut 8_000) {
                row = shorter;
            }
            candidate.placed[previous..end].copy_from_slice(&row.placed);
        }
        previous = end;
    }
    let score = super::Score::measure(p, &candidate, &mut Vec::new());
    (score.sheets <= count && score.marks < best.marks).then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gap_is_exact_even_at_diagonal_contact() {
        for k in [1, 1_000, 10_000_000] {
            assert_eq!(loss(3 * k, 4 * k, 5 * k), 0.);
            assert!(loss(4 * k, 3 * k - 1, 5 * k) > 0.);
            assert_eq!(loss(-k, 5 * k, 5 * k), 0.);
            assert_eq!(loss(-k, 5 * k - 1, 5 * k), 1.);
            assert_eq!(loss(-k, -2 * k, 5 * k), f64::from(6 * k));
        }
    }

    #[test]
    fn releasing_a_pair_separates_them_across_loads() {
        let shape = Shape {
            id: 0,
            w: 4,
            h: 8,
            turn: false,
        };
        let pos = Pose {
            w: 4,
            h: 8,
            ..Pose::default()
        };
        let mut work = Work {
            width: 4,
            limits: &[8, 8],
            gap: 1,
            shapes: &[shape, Shape { id: 1, ..shape }],
            poses: vec![pos; 2],
            weights: vec![[1.; MAX]; 2],
            rng: Rng(1),
            budget: &mut 1_000,
        };
        assert!(work.evaluate(false) > 0.);
        assert!(work.release(&[1, 0]).is_some());
        assert_eq!(work.evaluate(false), 0.);
        assert!(work.poses.iter().all(|a| a.load < 2));
        assert_ne!(work.poses[0].load, work.poses[1].load);
        assert!(work.release(&[0, 1]).is_none());
    }

    #[test]
    fn no_budget_means_no_provisional_placement_is_accepted() {
        let shape = Shape {
            id: 0,
            w: 4,
            h: 8,
            turn: true,
        };
        let mut work = Work {
            width: 8,
            limits: &[9],
            gap: 1,
            shapes: &[shape],
            poses: vec![Pose::default()],
            weights: vec![[1.; MAX]],
            rng: Rng(1),
            budget: &mut 0,
        };
        assert!(work.search(Phase::Initial).is_none());
        assert!(work.search(Phase::Rotate).is_none());
        assert!(work.search(Phase::Release).is_none());
    }
}
