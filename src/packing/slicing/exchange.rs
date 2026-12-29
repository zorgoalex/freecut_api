//! Eject a second part when no free slot can receive the incoming one.
//! A path in the exchange graph visits each sheet at most once. Rebuild
//! affected cut trees only if every part of the target was relocated.

use super::{area, frontier, solve, Goal, Layout, Part, Placed, Problem};
use crate::packing::{sheet_bound, CutQuality};
use std::cmp::Reverse;

// Adding one more part can require up to 2^(LIMIT+1) subsets per sheet.
const LIMIT: usize = 7;
type Slots = Vec<(u32, u32)>;

#[derive(Default)]
struct Fit {
    vacancy: Slots,
    eject: Vec<(usize, Slots)>,
}

// Unlike the cut frontiers, these are maximal free rectangles.
fn keep(slots: &mut Slots, w: u32, h: u32) {
    if w == 0 || h == 0 || slots.iter().any(|&(x, y)| x >= w && y >= h) {
        return;
    }
    slots.retain(|&(x, y)| x > w || y > h);
    slots.push((w, h));
}

fn fits(slots: &Slots, p: Part) -> bool {
    slots
        .iter()
        .any(|&(w, h)| p.w <= w && p.h <= h || p.rotate && p.h <= w && p.w <= h)
}

fn options(problem: &Problem, items: &[usize], budget: &mut usize) -> Option<Fit> {
    if items.len() > LIMIT {
        return Some(Fit::default());
    }
    let parts = items
        .iter()
        .map(|&id| problem.parts[id])
        .collect::<Vec<_>>();
    let board = problem.board;
    let (table, groups) = frontier(&parts, board, 1 << LIMIT, u64::MAX, budget)?;
    // Fit each sibling block on one side of the unknown slot, starting
    // with the entire sheet. State zero describes an extra part and a
    // singleton describes a replacement for any one copy of that type.
    let mut holes = vec![Slots::new(); table.len()];
    let root = table.len() - 1;
    holes[root].push((board.w, board.h));
    for mask in (1..=root).rev() {
        let (below, head) = holes.split_at_mut(mask);
        if head[0].is_empty() {
            continue;
        }
        let mut side = mask;
        while side > 0 {
            let room = &mut below[mask - side];
            let line = &table[side].single;
            *budget = budget.checked_sub(1 + head[0].len() * line.len())?;
            for &(w, h) in &head[0] {
                if let Some(b) = line.iter().find(|b| b.h <= h) {
                    if b.w < w {
                        keep(room, w - b.w, h);
                    }
                }
                if let Some(b) = line.iter().rev().find(|b| b.w <= w) {
                    if b.h < h {
                        keep(room, w, h - b.h);
                    }
                }
            }
            // Count down through the submultisets of mask. Dropping
            // one nonzero digit restores lower digits to mask's values.
            let step = groups
                .iter()
                .find(|g| side / g.stride % (g.members.len() + 1) != 0)?
                .stride;
            side = side - step + mask % step;
        }
    }
    let mut out = Fit {
        vacancy: std::mem::take(&mut holes[0]),
        eject: Vec::new(),
    };
    for g in groups {
        let id = items[g.members[0]];
        out.eject.push((id, std::mem::take(&mut holes[g.stride])));
    }
    out.eject.sort_by_key(|&(id, _)| {
        let p = problem.parts[id];
        area(p.w, p.h)
    });
    Some(out)
}

#[derive(Clone, Copy, Default)]
struct Link {
    sheet: usize,
    prev: usize,
    visited: u64,
}

// Breadth first, retaining just one path per displaced part. Entries
// in changed override the original slots after a successful transfer.
fn path(
    problem: &Problem,
    first: usize,
    slots: &[Fit],
    changed: &[Option<Fit>],
    closed: usize,
    mode: usize,
    budget: &mut usize,
) -> Option<Vec<(usize, usize, Option<usize>)>> {
    let mut parent = vec![Link::default(); problem.parts.len()];
    let mut pending = vec![first];
    parent[first].visited = 1u64 << closed;
    let mut start = 0;
    while start < pending.len() {
        let id = pending[start];
        start += 1;
        let p = problem.parts[id];
        let used = parent[id].visited;
        for cursor in 0..slots.len() {
            let i = if mode & 1 == 0 {
                cursor
            } else {
                slots.len() - 1 - cursor
            };
            let original = &slots[i];
            let bit = 1u64 << i;
            if used & bit != 0 {
                continue;
            }
            let sheet = changed[i].as_ref().unwrap_or(original);
            *budget = budget.checked_sub(1 + sheet.eject.len())?;
            if fits(&sheet.vacancy, p) {
                let mut moves = vec![(i, id, None)];
                let mut current = id;
                while current != first {
                    let step = parent[current];
                    moves.push((step.sheet, step.prev, Some(current)));
                    current = step.prev;
                }
                return Some(moves);
            }
            for (next, room) in &sheet.eject {
                if parent[*next].visited == 0 && fits(room, p) {
                    parent[*next] = Link {
                        sheet: i,
                        prev: id,
                        visited: used | bit,
                    };
                    pending.push(*next);
                }
            }
        }
    }
    None
}

fn transfer(
    problem: &Problem,
    sheets: &[&[Placed]],
    target: usize,
    slots: &[Fit],
    mode: usize,
    budget: &mut usize,
) -> Option<Layout> {
    let mut changed = (0..sheets.len()).map(|_| None).collect::<Vec<_>>();
    let mut owned = vec![Vec::<usize>::new(); sheets.len()];
    let mut pending = sheets[target].to_vec();
    pending.sort_by_key(|z| {
        let p = problem.parts[z.id];
        match mode / 2 {
            0 => (Reverse(z.rect.area()), 0),
            1 => (Reverse(u64::from(p.w.max(p.h))), p.w.min(p.h)),
            _ => (Reverse(u64::MAX - z.rect.area()), 0),
        }
    });
    // Avoid revisiting an identical order.
    if mode >= 2 {
        let mut first = sheets[target].to_vec();
        first.sort_by_key(|z| Reverse(z.rect.area()));
        if pending.iter().map(|z| z.id).eq(first.iter().map(|z| z.id)) {
            return None;
        }
    }
    for (k, a) in pending.iter().enumerate() {
        let moves = path(problem, a.id, slots, &changed, target, mode, budget)?;
        for (i, id, out) in moves {
            let ids = &mut owned[i];
            if ids.is_empty() {
                ids.extend(sheets[i].iter().map(|p| p.id));
            }
            if let Some(remove) = out {
                ids.retain(|&x| x != remove);
            }
            ids.push(id);
            if k + 1 != pending.len() {
                changed[i] = Some(options(problem, ids, budget)?);
            }
        }
    }
    let mut done = Layout::default();
    for (i, original) in sheets.iter().enumerate() {
        if i == target {
            continue;
        }
        let ids = &owned[i];
        if ids.is_empty() {
            done.placed.extend_from_slice(original);
        } else {
            // The vacant slot frontiers are constructive. Only rebuild
            // the actual cut trees once the source sheet is empty.
            let parts = ids.iter().map(|&i| problem.parts[i]).collect::<Vec<_>>();
            let mut found = solve(&parts, problem.board, 1 << (LIMIT + 1), budget)?;
            if found.ends.len() != 1 {
                return None;
            }
            for z in &mut found.placed {
                z.id = ids[z.id];
            }
            done.placed.extend(found.placed);
        }
        done.ends.push(done.placed.len());
    }
    Some(done)
}

pub(in crate::packing) fn improve(
    problem: &Problem,
    old: &Layout,
    quality: CutQuality,
) -> Option<Layout> {
    let count = old.ends.len();
    let n = problem.parts.len();
    if !matches!(problem.goal, Goal::Sheet { .. })
        || !(12..=48).contains(&count)
        || !(32..=192).contains(&n)
        || n > count * 6
        || (!problem.slicing() && quality != CutQuality::Max)
        || sheet_bound(&problem.parts, problem.board, count) >= count
    {
        return None;
    }
    close(problem, old)
}

pub(in crate::packing) fn close(problem: &Problem, old: &Layout) -> Option<Layout> {
    // Each sheet needs a bit in Link.visited. This pass only relocates
    // existing parts, so it cannot make up a deficit in the incumbent.
    if old.ends.len() > u64::BITS as usize || old.placed.len() != problem.parts.len() {
        return None;
    }
    let mut budget = 600_000;
    let sheets = old.sheets().collect::<Vec<_>>();
    if sheets.iter().any(|row| row.is_empty()) {
        return None;
    }
    let mut targets = sheets
        .iter()
        .enumerate()
        .filter(|(_, r)| r.len() <= LIMIT + 1)
        .map(|(i, row)| {
            let load = row.iter().map(|q| q.rect.area()).sum::<u64>();
            let largest = row.iter().map(|q| q.rect.area()).max().unwrap_or(0);
            (load, largest, i)
        })
        .collect::<Vec<_>>();
    targets.sort_unstable();
    let min = problem.parts.iter().map(|p| area(p.w, p.h)).min()?;
    if targets.first()?.0 + min > area(problem.board.w, problem.board.h) {
        return None;
    }
    let mut slots = Vec::new();
    for row in &sheets {
        slots.push(options(
            problem,
            &row.iter().map(|p| p.id).collect::<Vec<_>>(),
            &mut budget,
        )?);
    }
    // Large area first, longest side first or small area first. For
    // each order try both directions when visiting the receiving sheets.
    for mode in 0..6 {
        for &(_, _, i) in &targets {
            if budget < 32 || crate::admission::cancelled() {
                break;
            }
            if let Some(done) = transfer(problem, &sheets, i, &slots, mode, &mut budget) {
                return Some(done);
            }
        }
    }
    None
}

#[test]
fn predicted_slots_match_explicit_trees_with_and_without_an_ejection() {
    use crate::packing::{Board, Goal};
    let board = Board {
        w: 13,
        h: 11,
        gap: 1,
    };
    let p = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        transpose: false,
        source: vec![],
        parts: vec![
            Part {
                w: 4,
                h: 5,
                rotate: false,
            },
            Part {
                w: 6,
                h: 4,
                rotate: true,
            },
            Part {
                w: 4,
                h: 5,
                rotate: false,
            },
            Part {
                w: 3,
                h: 7,
                rotate: true,
            },
            Part {
                w: 8,
                h: 2,
                rotate: false,
            },
        ],
    };
    for n in 1..=p.parts.len() {
        let ids = (0..n).collect::<Vec<_>>();
        assert!(options(&p, &ids, &mut 0).is_none());
        let slots = options(&p, &ids, &mut 1_000_000).unwrap();
        assert_eq!(slots.eject.len(), if n < 3 { n } else { n - 1 });
        let tests = std::iter::once((None, &slots.vacancy))
            .chain(slots.eject.iter().map(|(i, room)| (Some(*i), room)));
        for (remove, room) in tests {
            let mut receiver = ids
                .iter()
                .copied()
                .filter(|&id| Some(id) != remove)
                .map(|id| p.parts[id])
                .collect::<Vec<_>>();
            for w in 2..=board.w {
                for h in 2..=board.h {
                    for rotate in [false, true] {
                        let add = Part { w, h, rotate };
                        receiver.push(add);
                        let result = solve(&receiver, board, 128, &mut 1_000_000).unwrap();
                        assert_eq!(
                            fits(room, add),
                            result.ends.len() == 1,
                            "n={n} remove={remove:?} w={w} h={h} rotate={rotate}"
                        );
                        receiver.pop();
                    }
                }
            }
        }
    }
}
