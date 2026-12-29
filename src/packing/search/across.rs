//! Best fit across all open sheets. A later sheet can have a flush
//! slot while first fit would split a much larger space on the first.
use super::{area, Choice, Fit, Goal, Layout, Order, Placed, Problem, Rect, Rule, Search, Split};

#[derive(Clone, Copy)]
// The same geometrical fit can instead favor a nearly full sheet,
// or let its utilization break ties on the main placement score.
enum Prefer {
    Slot,
    Full,
    Flush,
}

#[derive(Default)]
struct Sheet {
    free: Vec<Rect>,
    pieces: Vec<Placed>,
    used: u64,
}

fn proposal(
    p: &Problem,
    work: &mut Search,
    sheets: &mut [Sheet],
    rule: Rule,
    priority: Prefer,
) -> Option<Layout> {
    let board = p.board;
    let cap = area(board.w, board.h);
    work.set_order(&p.parts, rule.order);
    let mut count = 0;
    for j in 0..p.parts.len() {
        let id = work.order[j];
        let size = area(p.parts[id].w, p.parts[id].h);
        let mut pick: Option<(usize, Choice, (u64, u64, u64))> = None;
        // Consider one empty sheet only when none of the open ones
        // can accept this item. Never exceed the target inventory.
        for (i, s) in sheets.iter_mut().take(count + 1).enumerate() {
            if i == count {
                if pick.is_some() {
                    break;
                }
                s.free.clear();
                s.pieces.clear();
                s.free.push(Rect {
                    x: 0,
                    y: 0,
                    right: board.w,
                    bottom: board.h,
                });
                s.used = 0;
                count += 1;
            }
            if s.used + size > cap {
                continue;
            }
            if work.budget == 0 {
                return None;
            }
            std::mem::swap(&mut work.free, &mut s.free);
            let mut first = j;
            let found = work.choose(&p.parts, board, rule, (0, 0), &mut first, j + 1);
            std::mem::swap(&mut work.free, &mut s.free);
            if let Some(q) = found {
                let (a, b) = q.score;
                let key = match priority {
                    Prefer::Slot => (a, b, 0),
                    Prefer::Full => (cap - s.used, a, b),
                    Prefer::Flush => (a, cap - s.used, b),
                };
                if pick.is_none_or(|(_, _, s)| key < s) {
                    pick = Some((i, q, key));
                }
            }
        }
        let (i, q, _) = pick?;
        let s = &mut sheets[i];
        std::mem::swap(&mut work.free, &mut s.free);
        if p.slicing() {
            work.cut(q.slot, q.placed.rect, rule.split);
        } else {
            work.split_maximal(q.placed.rect);
        }
        std::mem::swap(&mut work.free, &mut s.free);
        s.pieces.push(q.placed);
        s.used += size;
    }
    let mut out = Layout::default();
    for q in &sheets[..count] {
        out.placed.extend_from_slice(&q.pieces);
        out.ends.push(out.placed.len());
    }
    Some(out)
}

pub(in crate::packing) fn find(p: &Problem, target: usize) -> Option<Layout> {
    use Fit::{Left, LongSide, ShortSide};
    use Order::{Area, Long, Perimeter, Short, Width};
    use Prefer::*;
    use Split::{Balanced, Horizontal, LargeOffcut, MaxRects, ShortAxis, Vertical};
    let n = p.parts.len();
    if !(24..=192).contains(&n) || target < 2 || !matches!(p.goal, Goal::Sheet { .. }) {
        return None;
    }
    let mut work = Search::new(n, 120_000);
    let mut sheets = (0..target).map(|_| Sheet::default()).collect::<Vec<_>>();
    let rules: &[_] = if p.slicing() {
        &[
            (Area, ShortSide, ShortAxis, Flush),
            (Long, ShortSide, ShortAxis, Slot),
            (Area, ShortSide, LargeOffcut, Flush),
            (Area, ShortSide, Horizontal, Slot),
            (Short, ShortSide, ShortAxis, Slot),
            (Perimeter, ShortSide, ShortAxis, Slot),
            (Perimeter, Fit::Area, Balanced, Slot),
            (Short, ShortSide, Balanced, Slot),
            (Width, Fit::Area, Vertical, Full),
            (Perimeter, Fit::Area, LargeOffcut, Flush),
            (Short, ShortSide, Vertical, Full),
        ]
    } else {
        &[
            (Area, ShortSide, MaxRects, Slot),
            (Short, Fit::Area, MaxRects, Flush),
            (Area, ShortSide, MaxRects, Full),
            (Short, LongSide, MaxRects, Flush),
            (Area, Left, MaxRects, Full),
            (Long, LongSide, MaxRects, Slot),
            (Order::Harmonic, ShortSide, MaxRects, Slot),
        ]
    };
    for &(order, fit, split, priority) in rules {
        let rule = Rule {
            order,
            fit,
            split,
            lookahead: 1,
        };
        if let Some(plan) = proposal(p, &mut work, &mut sheets, rule, priority) {
            return Some(plan);
        }
        if work.budget == 0 {
            break;
        }
    }
    None
}
