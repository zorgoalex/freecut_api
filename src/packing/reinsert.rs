//! Try moving one piece after the sheet memberships have settled.
//! Restrict candidates to positions supported by a sheet edge, some
//! other rectangle, or the original coordinate on one of the axes.

use super::{
    geometry::through_cuts, Layout, OptimizeRequest, Placed, Problem, Rect, Score, Solution,
    VacuumDirection,
};
use std::cell::OnceCell;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Contact {
    length: u64,
    voids: u64,
}

fn edge(a: u32, b: u32, c: u32, d: u32, gap: u32) -> u64 {
    u64::from(b.min(d).saturating_sub(a.max(c) + gap))
}

// The void along a horizontal line is the span between its extreme
// parts minus the occupied intervals and one gap per pair of neighbors.
// Integrate over the distinct vertical edges. Repeat with axes swapped.
pub(super) fn voids(row: &[Placed], gap: u32, horizontal: bool) -> u64 {
    let axes = |r: Rect| {
        if horizontal {
            (r.x, r.right, r.y, r.bottom - gap)
        } else {
            (r.y, r.bottom, r.x, r.right - gap)
        }
    };
    if let [a, b] = row {
        let (x, r, y, s) = axes(a.rect);
        let (u, w, v, t) = axes(b.rect);
        return super::area(
            x.saturating_sub(w).max(u.saturating_sub(r)),
            s.min(t).saturating_sub(y.max(v)),
        );
    }
    let mut local = [0; 48];
    let mut heap;
    let n = 2 * row.len();
    let breaks = if n <= local.len() {
        &mut local[..n]
    } else {
        heap = vec![0; n];
        heap.as_mut_slice()
    };
    for (p, slot) in row.iter().zip(breaks.chunks_exact_mut(2)) {
        let (_, _, a, b) = axes(p.rect);
        slot[0] = a;
        slot[1] = b;
    }
    breaks.sort_unstable();
    let mut total = 0;
    for z in breaks.windows(2) {
        if z[0] == z[1] {
            continue;
        }
        let (mut low, mut high, mut used) = (u32::MAX, 0, 0u64);
        for p in row {
            let (a, b, top, end) = axes(p.rect);
            if top <= z[0] && z[0] < end {
                low = low.min(a);
                high = high.max(b);
                used += u64::from(b - a);
            }
        }
        total += u64::from(high.saturating_sub(low)).saturating_sub(used) * u64::from(z[1] - z[0]);
    }
    total
}

pub(super) fn shared(row: &[Placed], gap: u32) -> u64 {
    let mut length = 0;
    for (i, p) in row.iter().enumerate() {
        let a = p.rect;
        for q in &row[..i] {
            let b = q.rect;
            if a.x == b.right || b.x == a.right {
                length += edge(a.y, a.bottom, b.y, b.bottom, gap);
            }
            if a.y == b.bottom || b.y == a.bottom {
                length += edge(a.x, a.right, b.x, b.right, gap);
            }
        }
    }
    length
}

fn contact(row: &[Placed], gap: u32) -> Contact {
    Contact {
        length: shared(row, gap),
        voids: voids(row, gap, true) + voids(row, gap, false),
    }
}

fn relocate(problem: &Problem, old: &Layout, budget: &mut usize) -> Option<Layout> {
    let board = problem.board;
    let mut scratch = Vec::new();
    let initial = Score::measure(problem, old, &mut scratch);
    let mut trial = old.clone();
    let mut best = initial;
    let mut cluster = contact(&old.placed, board.gap);
    let mut winner = None;
    let baseline = OnceCell::new();
    let mut x = Vec::new();
    let mut y = Vec::new();
    for (i, &piece) in old.placed.iter().enumerate() {
        let p = problem.parts[piece.id];
        for rotated in [false, true] {
            if rotated && (!p.rotate || p.w == p.h) {
                continue;
            }
            let (w, h) = if rotated { (p.h, p.w) } else { (p.w, p.h) };
            x.clear();
            y.clear();
            x.extend([0, piece.rect.x]);
            y.extend([0, piece.rect.y]);
            let sites = |v: &mut Vec<u32>, l: u32, r: u32, side: u32| {
                v.extend([l, r]);
                if l >= side {
                    v.push(l - side);
                }
                if r >= side {
                    v.push(r - side);
                }
            };
            for q in &old.placed {
                if q.id != piece.id {
                    sites(&mut x, q.rect.x, q.rect.right, w);
                    sites(&mut y, q.rect.y, q.rect.bottom, h);
                }
            }
            x.sort_unstable();
            x.dedup();
            y.sort_unstable();
            y.dedup();
            for &left in x.iter().take_while(|&&l| l + w <= board.w) {
                for &top in y.iter().take_while(|&&t| t + h <= board.h) {
                    if *budget == 0 {
                        return winner;
                    }
                    *budget -= 1;
                    if left == piece.rect.x && top == piece.rect.y && rotated == piece.rotated {
                        continue;
                    }
                    let r = Rect {
                        x: left,
                        y: top,
                        right: left + w,
                        bottom: top + h,
                    };
                    if old
                        .placed
                        .iter()
                        .any(|q| q.id != piece.id && r.intersects(q.rect))
                    {
                        continue;
                    }
                    trial.placed[i] = Placed {
                        id: piece.id,
                        rotated,
                        rect: r,
                    };
                    let score = Score::measure(problem, &trial, &mut scratch);
                    if !score.keeps_offcuts(initial)
                        || score.feed > initial.feed
                        || score.rank(initial) > best.rank(initial)
                    {
                        continue;
                    }
                    let value = contact(&trial.placed, board.gap);
                    if value.length < cluster.length
                        || value.voids > cluster.voids
                        || (score.rank(initial) == best.rank(initial) && value == cluster)
                    {
                        continue;
                    }
                    if problem.slicing()
                        && !through_cuts(&mut scratch, &|r, h| {
                            if h {
                                (r.y, r.bottom)
                            } else {
                                (r.x, r.right)
                            }
                        })
                    {
                        continue;
                    }
                    if !problem.protect_offcuts(old, &trial, &baseline) {
                        continue;
                    }
                    cluster = value;
                    best = score;
                    winner = Some(trial.clone());
                }
            }
        }
        trial.placed[i] = piece;
    }
    winner
}

pub(super) fn polish(
    req: &OptimizeRequest,
    source: &[Solution],
    axis: Option<VacuumDirection>,
    quality: super::CutQuality,
) -> Option<Vec<Solution>> {
    if axis.is_none()
        && !source
            .iter()
            .any(|s| (2..=48).contains(&s.placements.len()))
    {
        return None;
    }
    let (p, before) = Problem::read(req, source, axis, &[])?;
    let shorter = super::rounded::shorten(&p, &before);
    let mut changed = shorter.is_some();
    let mut current = shorter.unwrap_or_else(|| before.clone());
    let (mut budget, max_parts, mut probes, mut checks) =
        if matches!(p.goal, super::Goal::Feed { explicit: false }) {
            (3_200, 8, 26_000, 1024)
        } else if quality == super::CutQuality::Max {
            (42_000, 40, 320_000, 8192)
        } else {
            (0, 0, 0, 0)
        };
    let compact = budget > 0;
    // Per request, shared between all sheets. In Fast/Balanced allow
    // a few more candidates on the saw, where cuts constrain the search.
    use super::{CutQuality, Goal};
    let mut strip_budget = match (&p.goal, quality) {
        (Goal::Feed { explicit: true }, _) => 0,
        (Goal::Feed { explicit: false }, _) => 2_000,
        (Goal::Film { .. }, _) => 8_000,
        (Goal::Sheet { .. }, CutQuality::Max) => 48_000,
        (Goal::Sheet { slicing: true, .. }, CutQuality::Balanced) => 2_000,
        (Goal::Sheet { slicing: true, .. }, CutQuality::Fast) => 512,
        (Goal::Sheet { slicing: false, .. }, CutQuality::Balanced) => 256,
        (Goal::Sheet { slicing: false, .. }, CutQuality::Fast) => 128,
    };
    let (max_ordered, mut ordered_budget, mut ordered_checks) = match (&p.goal, quality) {
        (Goal::Sheet { .. }, CutQuality::Fast) => (8, 4500usize, 512usize),
        (Goal::Sheet { .. }, CutQuality::Balanced) => (10, 9000, 1200),
        _ => (0, 0, 0),
    };
    let mut row_budget = 24_000;
    let mut start = 0;
    for &end in &current.ends {
        if crate::admission::cancelled() {
            return None;
        }
        let n = end - start;
        if (2..=48).contains(&n) {
            let mut row = Layout {
                placed: current.placed[start..end].to_vec(),
                ends: vec![n],
            };
            let mut moved = false;
            if let Some(better) = super::rounded::rows::cheaper(&p, &row, &mut row_budget) {
                row = better;
                moved = true;
            }
            if budget > 0 && n <= 24 {
                for _ in 0..3 {
                    let Some(better) = relocate(&p, &row, &mut budget) else {
                        break;
                    };
                    row = better;
                    moved = true;
                }
            }
            if let Some(alternate) = super::strips::polish(&p, &row, compact) {
                row = alternate;
                moved = true;
            }
            if n <= max_parts && probes > 0 && checks > 0 {
                if let Some(alternate) =
                    super::slicing::first_cut(&p, &row, &mut probes, &mut checks)
                {
                    row = alternate;
                    moved = true;
                }
            }
            if strip_budget > 0 {
                if let Some(alternate) = super::offcuts::reserve_strip(&p, &row, &mut strip_budget)
                {
                    row = alternate;
                    moved = true;
                }
            }
            if n <= max_ordered && ordered_budget > 0 && ordered_checks > 0 {
                if let Some(tree) =
                    super::slicing::ordered_cut(&p, &row, &mut ordered_budget, &mut ordered_checks)
                {
                    row = tree;
                    moved = true;
                }
            }
            if let Some(tree) = super::offcuts::turn(&p, &row) {
                row = tree;
                moved = true;
            }
            if moved {
                current.placed[start..end].copy_from_slice(&row.placed);
                changed = true;
            }
        }
        start = end;
    }
    if crate::admission::cancelled() {
        return None;
    }
    if let Some(cheaper) = super::relax::improve(&p, &current) {
        current = cheaper;
        changed = true;
    }
    let moved = super::transfer::shorten(&p, &current)
        .or_else(|| super::transfer::sheets::improve(&p, &current, quality));
    let best = moved.as_ref().unwrap_or(&current);
    if let Some(mut dense) = super::slicing::repack(&p, best, quality)
        .or_else(|| super::relax::retry(&p, best))
        .or_else(|| super::repeated::improve(&p, best, quality))
    {
        dense.compact_sheet(&p);
        let shorter = super::transfer::shorten(&p, &dense);
        if let Some(found) = p.emit(shorter.as_ref().unwrap_or(&dense), source, &before) {
            return Some(found);
        }
    }
    if let Some(layout) = moved {
        if let Some(found) = p.emit(&layout, source, &before) {
            return Some(found);
        }
    }
    if changed {
        p.emit(&current, source, &before)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn placed(id: usize, x: u32, y: u32, w: u32, h: u32, gap: u32) -> Placed {
        Placed {
            id,
            rotated: false,
            rect: Rect {
                x,
                y,
                right: x + w + gap,
                bottom: y + h + gap,
            },
        }
    }

    #[test]
    fn only_extra_clearance_counts_as_a_corridor() {
        let a = placed(0, 0, 0, 400, 300, 10);
        let b = placed(1, 430, 200, 100, 200, 10);
        let c = placed(2, 540, 200, 200, 200, 10);
        let score = contact(&[a, b, c], 10);
        assert_eq!(score.length, 200);
        assert_eq!(score.voids, 20 * 100);
        let compact = contact(
            &[
                a,
                placed(1, 410, 200, 100, 200, 10),
                placed(2, 520, 200, 200, 200, 10),
            ],
            10,
        );
        assert_eq!(compact.length, 300);
        assert_eq!(compact.voids, 0);
    }

    #[test]
    fn relocation_removes_an_internal_gap_and_keeps_a_cut_tree() {
        use crate::packing::{Board, Goal, Part};
        let row = Layout {
            placed: vec![
                placed(0, 0, 0, 500, 600, 0),
                placed(1, 700, 300, 200, 300, 0),
            ],
            ends: vec![2],
        };
        let p = Problem {
            board: Board {
                w: 1000,
                h: 1000,
                gap: 0,
            },
            parts: row
                .placed
                .iter()
                .map(|v| Part {
                    w: v.rect.width(),
                    h: v.rect.height(),
                    rotate: false,
                })
                .collect(),
            goal: Goal::Sheet {
                slicing: true,
                protect_lead: false,
            },
            transpose: false,
            source: vec![],
        };
        assert!(relocate(&p, &row, &mut 0).is_none());
        let revised = relocate(&p, &row, &mut 100).unwrap();
        let value = contact(&revised.placed, 0);
        assert!(value.length > 0);
        assert_eq!(value.voids, 0);
        let old = Score::measure(&p, &row, &mut Vec::new());
        assert!(Score::measure(&p, &revised, &mut Vec::new()).keeps_offcuts(old));
        assert!(!revised.placed[0].rect.intersects(revised.placed[1].rect));
    }
}
