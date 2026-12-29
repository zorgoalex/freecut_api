//! A free cutting tool needs the specified clearance between physical
//! edges, including round corners. Padded rectangular lower bounds do
//! not rule out a tighter packing here. A full cut cannot use this pass.
use super::{area, offcuts::stop_at, Board, Goal, Layout, Placed, Problem, Rect, Score};

pub(super) mod rows;

// A full-width gap on either axis is sufficient, but two free corners
// may be closer on both axes and still meet the Euclidean clearance.
// Test the actual distance at the outer edges of existing loads.
fn along_edge(row: &[Placed], board: Board, w: u32, h: u32, across: bool) -> Option<Rect> {
    if w > board.w || h > board.h {
        return None;
    }
    let far = if across { board.h - h } else { board.w - w };
    let side = if across { h } else { w };
    let mut best = None;
    let sites = [0, far].into_iter().chain(row.iter().map(|p| {
        if across {
            p.rect.bottom
        } else {
            p.rect.right
        }
    }));
    for a in sites {
        if a > far {
            continue;
        }
        let b = a + side;
        let mut stop = 0;
        for q in row {
            let r = q.rect;
            let (lo, hi, end) = if across {
                (r.y, r.bottom, r.right)
            } else {
                (r.x, r.right, r.bottom)
            };
            if a < hi && b > lo {
                stop = stop.max(stop_at(end, (hi - a).min(b - lo), board.gap));
            }
        }
        let (x, y) = if across { (stop, a) } else { (a, stop) };
        if x + w <= board.w && y + h <= board.h && best.is_none_or(|(s, t, _)| (stop, a) < (s, t)) {
            best = Some((
                stop,
                a,
                Rect {
                    x,
                    y,
                    right: x + w,
                    bottom: y + h,
                },
            ));
        }
    }
    best.map(|(_, _, r)| r)
}

#[derive(Clone, Copy)]
enum Rule {
    Envelope,
    Lowest,
    Feed,
}
fn rebuild(problem: &Problem, target: usize, rule: Rule, budget: &mut usize) -> Option<Layout> {
    let board = problem.board;
    let mut order = (0..problem.parts.len()).collect::<Vec<_>>();
    let turn = match &problem.goal {
        Goal::Film { along_x, .. } if matches!(rule, Rule::Feed) => *along_x,
        _ => board.w > board.h,
    };
    order.sort_by_key(|&id| {
        let p = problem.parts[id];
        let (low, high) = (p.w.min(p.h), p.w.max(p.h));
        std::cmp::Reverse(match rule {
            Rule::Envelope => (area(p.w, p.h), high),
            Rule::Lowest => (u64::from(p.w + p.h), low),
            Rule::Feed => (u64::from(high), low),
        })
    });
    let mut sheets: Vec<Vec<Placed>> = vec![];
    for id in order {
        let p = problem.parts[id];
        let mut best = None;
        for i in 0..=sheets.len().min(target - 1) {
            if best.is_some() && i == sheets.len() {
                break;
            }
            let row = sheets.get(i).map_or(&[][..], |s| &s[..]);
            let (mut width, mut depth) = (0, 0);
            for item in row {
                let r = item.rect;
                width = width.max(r.right);
                depth = depth.max(r.bottom);
            }
            if turn {
                std::mem::swap(&mut width, &mut depth);
            }
            for rotated in [false, true] {
                if rotated && (!p.rotate || p.w == p.h) {
                    continue;
                }
                let (w, h) = if rotated { (p.h, p.w) } else { (p.w, p.h) };
                for across in [turn, !turn] {
                    let cost = (1 + row.len()) * (2 + row.len());
                    if cost > *budget {
                        *budget = 0;
                        return None;
                    }
                    *budget -= cost;
                    let Some(r) = along_edge(row, board, w, h, across) else {
                        continue;
                    };
                    let (u, v) = if turn {
                        (r.bottom, r.right)
                    } else {
                        (r.right, r.bottom)
                    };
                    let (x, y) = (width.max(u), depth.max(v));
                    let score = match rule {
                        Rule::Envelope => (area(x, y) - area(width, depth), y),
                        Rule::Lowest => (u64::from(v), u),
                        Rule::Feed => (u64::from(y - depth), x - width),
                    };
                    if best.is_none_or(|(s, _, _)| score < s) {
                        best = Some((
                            score,
                            i,
                            Placed {
                                rect: r,
                                rotated,
                                id,
                            },
                        ));
                    }
                }
            }
        }
        let (_, index, item) = best?;
        if index == sheets.len() {
            sheets.push(Vec::new());
        }
        sheets[index].push(item);
    }
    let mut result = Layout::default();
    for mut sheet in sheets {
        result.placed.append(&mut sheet);
        result.ends.push(result.placed.len());
    }
    Some(result)
}

pub(super) fn improve(problem: &Problem, old: &Layout) -> Option<Layout> {
    let board = problem.board;
    let n = problem.parts.len();
    let target = old
        .ends
        .len()
        .checked_sub(usize::from(old.placed.len() == n))?;
    if board.gap == 0 || problem.slicing() || n > 64 || !(1..=16).contains(&target) {
        return None;
    }
    // A radius gap/2 around each part removes (1-pi/4) gap² from
    // its bounding rectangle. The same applies to the board. Round
    // the total possible saving upwards for a necessary area check.
    let used = problem.parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    let budget_area = area(board.w, board.h) * target as u64;
    let credit = area(board.gap, board.gap).div_ceil(10_000) * 2147 * (n - target) as u64;
    if used > budget_area + credit {
        return None;
    }
    let mut budget = 48_000;
    rebuild(problem, target, Rule::Envelope, &mut budget).or_else(|| {
        if n > 24 {
            return None;
        }
        rebuild(problem, target, Rule::Lowest, &mut budget)
    })
}

// A corner can also shorten the occupied length or keep a load just
// below a tariff mark. For the same bill preserve the offcuts too.
pub(super) fn shorten(problem: &Problem, old: &Layout) -> Option<Layout> {
    let n = problem.parts.len();
    let target = old.ends.len();
    if !matches!(problem.goal, Goal::Film { .. })
        || problem.board.gap == 0
        || !(2..=64).contains(&n)
        || old.placed.len() != n
        || !(1..=16).contains(&target)
    {
        return None;
    }
    let mut budget = 56_000;
    let mut scratch = Vec::new();
    let initial = Score::measure(problem, old, &mut scratch);
    let mut best = initial;
    let mut winner = None;
    for rule in [Rule::Feed, Rule::Lowest, Rule::Envelope] {
        if let Some(mut result) = rebuild(problem, target, rule, &mut budget) {
            result.align_offcuts(problem.board);
            let score = Score::measure(problem, &result, &mut scratch);
            if score.eligible(best, &problem.goal, false)
                && (score.sheets < initial.sheets
                    || score.marks < initial.marks
                    || score.keeps_offcuts(initial))
            {
                winner = Some(result);
                best = score;
            }
        }
        if budget == 0 {
            break;
        }
    }
    winner
}
