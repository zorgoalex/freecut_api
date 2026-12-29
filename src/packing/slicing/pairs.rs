//! Reassign pieces across two sheets after the single-sheet passes.
//! All joins are slicing trees, so this pass also works on a panel saw.

use super::{area, frontiers, reconstruct, Child, Entry, Layout, Problem};
use crate::packing::{Goal, OptimizeRequest, Score, Solution, VacuumDirection, SCALE};
use std::cell::OnceCell;

const MAX_PAIRS: usize = 14;
const MAX_PIECES: usize = 20;
const MAX_STATES: usize = 1024;

/// Start at the end, where incomplete loads tend to concentrate.
/// Each accepted change preserves the full set of physical instances.
/// Re-emit against the original stock prefix, including when a sheet
/// disappears in the middle of a sequence of different stock IDs.
pub(in crate::packing) fn polish_pairs(
    req: &OptimizeRequest,
    source: &[Solution],
    axis: Option<VacuumDirection>,
) -> Option<Vec<Solution>> {
    if !(2..=16).contains(&source.len()) {
        return None;
    }
    let (problem, prior) = Problem::read(req, source, axis, &[])?;
    let mut sheets = prior.sheets().map(<[_]>::to_vec).collect::<Vec<_>>();
    let mut budget = 256_000;
    let mut attempts = MAX_PAIRS;
    let mut changed = false;
    let mut pair = Layout::default();
    'pairs: for j in (1..sheets.len()).rev() {
        for i in (0..j).rev() {
            if attempts == 0 || budget == 0 {
                break 'pairs;
            }
            attempts -= 1;
            let n = sheets[i].len() + sheets[j].len();
            if !(3..=MAX_PIECES).contains(&n) {
                continue;
            }
            pair.placed.clone_from(&sheets[i]);
            pair.placed.extend_from_slice(&sheets[j]);
            pair.ends.clear();
            pair.ends.extend([sheets[i].len(), n]);
            let Some(mut revised) = best_pair(&problem, &pair, &mut budget) else {
                continue;
            };
            changed = true;
            if revised.ends.len() == 1 {
                sheets[i] = revised.placed;
                sheets.remove(j);
                break;
            }
            sheets[j] = revised.placed.split_off(revised.ends[0]);
            sheets[i] = revised.placed;
        }
    }
    if !changed {
        return None;
    }
    let mut result = Layout::default();
    for mut sheet in sheets {
        result.placed.append(&mut sheet);
        result.ends.push(result.placed.len());
    }
    problem.emit(&result, source, &prior)
}

// A film frontier has its least width at the first entry and least
// height at the last. A longer dimension cannot reduce the number of
// marks crossed. On ordinary sheets keep all width/height tradeoffs.
fn shapes(goal: &Goal, entry: &Entry) -> std::ops::Range<usize> {
    let n = entry.single.len();
    match goal {
        Goal::Film { along_x: true, .. } => 0..n.min(1),
        Goal::Film { along_x: false, .. } => n.saturating_sub(1)..n,
        _ => 0..n,
    }
}

fn best_pair(problem: &Problem, old: &Layout, budget: &mut usize) -> Option<Layout> {
    let board = problem.board;
    let n = old.placed.len();
    let mut scratch = Vec::new();
    let initial = Score::measure(problem, old, &mut scratch);
    let mut best = initial;
    let mut winner = None;
    let mut trial = Layout::default();
    let baseline = OnceCell::new();
    // Bound the cross product of two long, non-dominated frontiers.
    let mut checks = 8192;
    for (kind, table, mut groups) in frontiers(problem, old, MAX_STATES, budget) {
        let root = table.len() - 1;
        let mut offer = |a: Child, b: Option<Child>| {
            let size = |c: Child| {
                let s = table[c.0].single[c.1];
                (s.w - board.gap, s.h - board.gap)
            };
            let (w, h) = size(a);
            let (x, y) = b.map_or((0, 0), size);
            let count = 1 + usize::from(b.is_some());
            if count == best.sheets {
                if let Goal::Film { meter, along_x } = &problem.goal {
                    let (u, v) = if *along_x { (w, x) } else { (h, y) };
                    let marks = |len: u32| meter.marks_passed(len as f64 / SCALE);
                    let total = marks(u) + if b.is_some() { marks(v) } else { 0 };
                    if (total, u64::from(u + v)) >= (best.marks, best.feed) {
                        return;
                    }
                } else if count == initial.sheets && area(w, h) + area(x, y) > initial.bbox {
                    return;
                }
            }
            for group in &mut groups {
                group.consumed = 0;
            }
            trial.placed.clear();
            trial.ends.clear();
            for c in std::iter::once(a).chain(b) {
                reconstruct(&table, &mut groups, c, 0, 0, &mut trial);
                trial.ends.push(trial.placed.len());
            }
            trial.align_offcuts(board);
            let score = Score::measure(problem, &trial, &mut scratch);
            // At the same bill keep both offcuts, the envelope and the
            // fill of the busier loads even when the film gets shorter.
            if score.sheets == initial.sheets
                && score.marks == initial.marks
                && !score.keeps_offcuts(initial)
            {
                return;
            }
            if score.eligible(initial, &problem.goal, false)
                && score.rank(initial) < best.rank(initial)
                && problem.protect_offcuts(old, &trial, &baseline)
            {
                best = score;
                winner = Some(trial.clone());
            }
        };
        if !table[root].single.is_empty() {
            for j in shapes(&problem.goal, &table[root]) {
                offer((root, j), None);
            }
            break;
        }
        for (a, b) in kind.splits(n, root) {
            if matches!(problem.goal, Goal::Sheet { .. })
                && table[a].net.min(table[b].net) > initial.min_used
            {
                continue;
            }
            for i in shapes(&problem.goal, &table[a]) {
                for k in shapes(&problem.goal, &table[b]) {
                    if checks == 0 {
                        return winner;
                    }
                    checks -= 1;
                    offer((a, i), Some((b, k)));
                }
            }
        }
    }
    winner
}
