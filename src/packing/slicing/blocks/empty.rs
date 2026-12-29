//! Try to close a sheet, starting with the least occupied one.
//! Rebuilding two receiving sheets together permits exchanges even
//! when neither could have accepted the piece on its own.

use super::{area, unpack, Forest, Layout};
use crate::packing::{Placed, Problem};
use std::cmp::Reverse;

const WINDOW: usize = 9;

fn load(pieces: &[Placed]) -> u64 {
    pieces.iter().map(|p| p.rect.area()).sum()
}

// A part wider than half the sheet must overlap every other such
// part in X. Their Y intervals must therefore be disjoint. Use the
// cheaper legal orientation for this bound, separately on each axis.
fn can_split(problem: &Problem, pieces: &[Placed], minimum: u64, capacity: u64) -> bool {
    let board = problem.board;
    let charge = |w: u32, h: u32| {
        [
            if w > board.w / 2 { h } else { 0 },
            if h > board.h / 2 { w } else { 0 },
        ]
    };
    let mut total = [0; 2];
    let mut needs = [[0; 2]; WINDOW];
    for (i, piece) in pieces.iter().enumerate() {
        let w = piece.rect.width();
        let h = piece.rect.height();
        let a = charge(w, h);
        let b = if problem.parts[piece.id].rotate && h <= board.w && w <= board.h {
            charge(h, w)
        } else {
            a
        };
        for j in 0..2 {
            needs[i][j] = a[j].min(b[j]);
            total[j] += needs[i][j];
        }
    }
    if total[0] > board.h * 2 || total[1] > board.w * 2 {
        return false;
    }

    // One nonempty subset of the existing pieces must fit without
    // the incoming piece. Its complement must fit together with it.
    let mut sums = [0; 1 << (WINDOW - 1)];
    let mut demand = [[0; 2]; 1 << (WINDOW - 1)];
    for mask in 1usize..1usize << (pieces.len() - 1) {
        let i = mask.trailing_zeros() as usize;
        let rest = mask & (mask - 1);
        sums[mask] = sums[rest] + pieces[i].rect.area();
        for j in 0..2 {
            demand[mask][j] = demand[rest][j] + needs[i][j];
        }
        let [height, width] = demand[mask];
        if (minimum..=capacity).contains(&sums[mask])
            && height.max(total[0] - height) <= board.h
            && width.max(total[1] - width) <= board.w
        {
            return true;
        }
    }
    false
}

fn receive(
    problem: &Problem,
    first: &[Placed],
    second: &[Placed],
    incoming: Placed,
    budget: &mut usize,
) -> Option<Layout> {
    let n = first.len() + second.len() + 1;
    if n > WINDOW {
        return None;
    }
    let mut pieces = [incoming; WINDOW];
    pieces[..first.len()].copy_from_slice(first);
    pieces[first.len()..n - 1].copy_from_slice(second);
    let board = problem.board;
    let capacity = area(board.w, board.h);
    let used = load(&pieces[..n]);
    let pair = !second.is_empty();
    let slack = (capacity * (1 + u64::from(pair))).checked_sub(used)?;
    if pair {
        *budget = budget.saturating_sub(1 << (n - 1));
        if !can_split(
            problem,
            &pieces[..n],
            used.saturating_sub(capacity),
            capacity,
        ) {
            return None;
        }
    }
    *budget = budget.saturating_sub(4 << n);
    if *budget == 0 {
        return None;
    }
    let parts = pieces.map(|p| problem.parts[p.id]);
    let mut forest = Forest::new(&parts[..n], board, slack);
    forest.budget = *budget;
    let Some(assignment) = forest.assign(pair) else {
        *budget = 0;
        return None;
    };
    *budget = forest.budget;
    let mut layout = unpack(&parts[..n], &forest, assignment)?;
    for item in &mut layout.placed {
        item.id = pieces[item.id].id;
    }
    Some(layout)
}

pub(in crate::packing) fn empty_sheet(problem: &Problem, old: &Layout) -> Option<Layout> {
    let count = old.ends.len();
    let n = problem.parts.len();
    // Only try small groups on jobs with enough alternative sheets.
    if !(5..=48).contains(&count)
        || !(20..=192).contains(&n)
        || n > count * 5
        || old.placed.len() != n
    {
        return None;
    }
    let (target, group) = old
        .sheets()
        .enumerate()
        .min_by_key(|(_, s)| (load(s), s.len()))?;
    if group.len() <= WINDOW {
        if let Some(done) = transfer(problem, old, target, 160_000) {
            return Some(done);
        }
    }

    // One large piece can be harder to move than several smaller
    // pieces of greater total area. Try up to three other targets,
    // keeping the successful prefix of the original search unchanged.
    let mut order = old
        .sheets()
        .enumerate()
        .filter(|&(i, g)| i != target && g.len() <= WINDOW)
        .map(|(i, g)| {
            (
                g.iter().map(|p| p.rect.area()).max().unwrap_or(0),
                load(g),
                i,
            )
        })
        .collect::<Vec<_>>();
    order.sort_unstable();
    for &(_, _, index) in order.iter().take(3) {
        if let Some(done) = transfer(problem, old, index, 60_000) {
            return Some(done);
        }
    }
    None
}

fn transfer(problem: &Problem, old: &Layout, target: usize, mut budget: usize) -> Option<Layout> {
    let capacity = area(problem.board.w, problem.board.h);
    // Work on a private copy. If any transfer fails, every sheet
    // including the partially emptied one keeps its original layout.
    let mut sheets = old.sheets().map(<[_]>::to_vec).collect::<Vec<_>>();
    let mut pending = sheets.remove(target);
    pending.sort_by_key(|z| Reverse((z.rect.area(), z.id)));
    let mut free = sheets
        .iter()
        .map(|s| capacity.saturating_sub(load(s)))
        .collect::<Vec<_>>();

    let mut windows = Vec::new();
    for incoming in pending {
        let demand = incoming.rect.area();
        windows.clear();
        // Prefer a single receiving sheet, then the greatest amount
        // of available space. This also fixes ties across runs.
        for i in 0..sheets.len() {
            if sheets[i].len() >= WINDOW {
                continue;
            }
            if free[i] >= demand {
                windows.push((false, Reverse(free[i]), i, i));
            }
            for j in i + 1..sheets.len() {
                let available = free[i] + free[j];
                if sheets[i].len() + sheets[j].len() < WINDOW && available >= demand {
                    windows.push((true, Reverse(available), i, j));
                }
            }
        }
        windows.sort_unstable();
        let mut moved = false;
        for &(pair, _, i, j) in &windows {
            if budget == 0 || crate::admission::cancelled() {
                return None;
            }
            let second = if pair { sheets[j].as_slice() } else { &[] };
            let Some(mut out) = receive(problem, &sheets[i], second, incoming, &mut budget) else {
                continue;
            };
            if pair {
                sheets[j] = out.placed.split_off(out.ends[0]);
                free[j] = capacity - load(&sheets[j]);
            }
            sheets[i] = out.placed;
            free[i] = capacity - load(&sheets[i]);
            moved = true;
            break;
        }
        if !moved {
            return None;
        }
    }
    let mut out = Layout::default();
    for mut sheet in sheets {
        out.placed.append(&mut sheet);
        out.ends.push(out.placed.len());
    }
    Some(out)
}

#[test]
fn moving_several_narrow_pieces_can_beat_moving_one_wide_piece() {
    use crate::packing::{Board, Goal, Part, Rect};
    // The lightest sheet has one 60-wide piece. No other pair of
    // sheets has more than 49 free in total. The next sheet has
    // four 17-wide strips, which can use separate gaps instead.
    let board = Board {
        w: 100,
        h: 100,
        gap: 2,
    };
    let mut problem = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: true,
        },
        transpose: false,
        parts: Vec::new(),
        source: Vec::new(),
    };
    let mut old = Layout::default();
    let row = [20, 21, 21, 21];
    for sheet in [&[60][..], &[17; 4], &row, &row, &row, &row] {
        let mut x = 0;
        for &w in sheet {
            let id = old.placed.len();
            old.placed.push(Placed {
                id,
                rotated: false,
                rect: Rect {
                    x,
                    y: 0,
                    right: x + w,
                    bottom: 100,
                },
            });
            problem.parts.push(Part {
                w,
                h: 100,
                rotate: false,
            });
            x += w;
        }
        old.ends.push(old.placed.len());
    }
    assert!(transfer(&problem, &old, 0, 160_000).is_none());
    let saved = empty_sheet(&problem, &old).unwrap();
    assert_eq!(saved.ends.len(), 5);
    assert_eq!(old.ends.len(), 6);
    let mut ids = Vec::new();
    for sheet in saved.sheets() {
        let mut next = 0;
        for p in sheet {
            assert_eq!(p.rect.x, next);
            assert_eq!((p.rect.y, p.rect.bottom), (0, 100));
            assert_eq!(p.rect.width(), problem.parts[p.id].w);
            assert!(!p.rotated);
            next = p.rect.right;
            ids.push(p.id);
        }
        assert!(next <= 100);
    }
    ids.sort_unstable();
    assert_eq!(ids, (0..21).collect::<Vec<_>>());
}

#[test]
fn a_failed_window_keeps_the_budget_for_the_next_transfer() {
    use crate::packing::{Board, Goal, Part, Rect};
    let mut problem = Problem {
        board: Board {
            w: 100,
            h: 100,
            gap: 1,
        },
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: true,
        },
        transpose: false,
        parts: Vec::new(),
        source: Vec::new(),
    };
    let pieces = [(80, 60), (70, 30), (70, 30), (51, 70), (51, 70), (51, 40)].map(|(w, h)| {
        let id = problem.parts.len();
        problem.parts.push(Part {
            w,
            h,
            rotate: false,
        });
        Placed {
            id,
            rotated: false,
            rect: Rect {
                x: 0,
                y: 0,
                right: w,
                bottom: h,
            },
        }
    });
    let mut budget = 1_000;
    // The incoming piece cannot share a single sheet with this pair.
    assert!(receive(&problem, &pieces[..2], &[], pieces[2], &mut budget).is_none());
    assert_eq!(budget, 1_000 - (4 << 3));

    // The other three pieces fit two sheets by area. All three are
    // wider than half, and any pair needs more than 100 in height.
    let pair = &pieces[3..];
    let capacity = 10_000;
    let minimum = load(pair).saturating_sub(capacity);
    assert!(!can_split(&problem, pair, minimum, capacity));
    // Turning the incoming piece releases the vertical constraint.
    problem.parts[5].rotate = true;
    assert!(can_split(&problem, pair, minimum, capacity));
    let done = receive(&problem, &pair[..1], &pair[1..2], pair[2], &mut budget).unwrap();
    assert_eq!(done.ends.len(), 2);
    assert!(done.placed.iter().any(|p| p.id == 5 && p.rotated));
}

#[test]
fn the_window_bounds_keep_known_partitions_of_rectangular_sheets() {
    use crate::packing::{Board, Goal, Part, Rect};
    let board = Board {
        w: 101,
        h: 79,
        gap: 1,
    };
    let capacity = area(board.w, board.h);
    let mut seed = 1559u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 8
    };
    for count in 3..=WINDOW {
        for _ in 0..48 {
            let mut problem = Problem {
                board,
                goal: Goal::Sheet {
                    slicing: true,
                    protect_lead: true,
                },
                transpose: false,
                parts: Vec::new(),
                source: Vec::new(),
            };
            let mut cuts = Vec::new();
            let split = 1 + next() as usize % (count - 1);
            for n in [split, count - split] {
                let mut leaves = vec![(board.w, board.h)];
                while leaves.len() < n {
                    let i = leaves
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, &(w, h))| area(w, h))
                        .unwrap()
                        .0;
                    let (w, h) = leaves.swap_remove(i);
                    if w > h {
                        let a = 2 + next() % (w - 3);
                        leaves.extend([(a, h), (w - a, h)]);
                    } else {
                        let a = 2 + next() % (h - 3);
                        leaves.extend([(w, a), (w, h - a)]);
                    }
                }
                let start = cuts.len();
                for (w, h) in leaves {
                    let rotate = next().is_multiple_of(2);
                    let rotated = rotate && w <= board.h && next().is_multiple_of(2);
                    let id = cuts.len();
                    let (a, b) = if rotated { (h, w) } else { (w, h) };
                    problem.parts.push(Part { w: a, h: b, rotate });
                    cuts.push(Placed {
                        id,
                        rotated: false,
                        rect: Rect {
                            x: 0,
                            y: 0,
                            right: a,
                            bottom: b,
                        },
                    });
                }
                assert!(Forest::new(&problem.parts[start..], board, 0).can_share_sheet());
            }
            cuts.rotate_left(next() as usize % count);
            assert!(can_split(&problem, &cuts, capacity, capacity));
        }
    }
}
