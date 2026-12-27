//! Jointly select the next rectangle and the free space. A fixed sequence
//! can miss narrow gaps even when the location for every part is optimal.
use super::{area, Board, Choice, Goal, Layout, Placed, Problem, Rect, Search};

#[derive(Clone, Copy)]
enum Rule {
    Contact,
    ContactArea,
    LongSide,
    ShortRemainder,
    AreaRemainder,
    ShortLongAxis,
    LongRemainder,
}

fn contact(r: Rect, board: Board, adjacent: &[Rect]) -> u64 {
    let mut length = 0;
    if r.x == 0 || r.right == board.w {
        length += r.height();
    }
    if r.y == 0 || r.bottom == board.h {
        length += r.width();
    }
    for a in adjacent {
        if a.x == r.right || a.right == r.x {
            length += r.bottom.min(a.bottom).saturating_sub(r.y.max(a.y));
        }
        if a.y == r.bottom || a.bottom == r.y {
            length += r.right.min(a.right).saturating_sub(r.x.max(a.x));
        }
    }
    u64::MAX - u64::from(length)
}

fn touches(r: Rect, space: Rect) -> bool {
    ((r.x == space.right || r.right == space.x) && r.y < space.bottom && r.bottom > space.y)
        || ((r.y == space.bottom || r.bottom == space.y) && r.x < space.right && r.right > space.x)
}

impl Search {
    fn joint_choice(
        &mut self,
        p: &Problem,
        rule: Rule,
        placed: &[Placed],
        adjacent: &mut Vec<Rect>,
    ) -> Option<Choice> {
        use Rule::*;
        let mut best: Option<Choice> = None;
        self.budget = self
            .budget
            .saturating_sub(self.order.len() * self.free.len());
        if self.budget == 0 {
            return None;
        }
        for (slot, &space) in self.free.iter().enumerate() {
            if matches!(rule, Contact | ContactArea) {
                // A maximal space is empty. Only its four boundaries
                // can have neighbors, for every orientation tried here.
                self.budget = self.budget.saturating_sub(placed.len());
                adjacent.clear();
                adjacent.extend(placed.iter().map(|q| q.rect).filter(|&r| touches(r, space)));
            }
            for (index, &id) in self.order.iter().enumerate() {
                let part = p.parts[id];
                for rotated in [false, true] {
                    if rotated && (!part.rotate || part.w == part.h) {
                        continue;
                    }
                    let (w, h) = if rotated {
                        (part.h, part.w)
                    } else {
                        (part.w, part.h)
                    };
                    if w > space.width() || h > space.height() {
                        continue;
                    }
                    let rect = Rect {
                        x: space.x,
                        y: space.y,
                        right: space.x + w,
                        bottom: space.y + h,
                    };
                    let dx = space.width() - w;
                    let dy = space.height() - h;
                    let short = u64::from(dx.min(dy));
                    let long = u64::from(dx.max(dy));
                    let score = match rule {
                        Contact | ContactArea => {
                            if best.is_some_and(|b| b.score.0 < u64::MAX - u64::from(2 * (w + h))) {
                                continue;
                            }
                            self.budget = self.budget.saturating_sub(adjacent.len());
                            if self.budget == 0 {
                                return None;
                            }
                            let tie = if matches!(rule, ContactArea) {
                                u64::MAX - rect.area()
                            } else {
                                (index * self.free.len() + slot) as u64
                            };
                            (contact(rect, p.board, adjacent), tie)
                        }
                        LongSide => (long, short),
                        _ => {
                            // A complete fill outranks a flush side.
                            let rank = match rule {
                                AreaRemainder => space.area() - rect.area(),
                                LongRemainder => long,
                                _ => short,
                            };
                            (u64::from(long != 0), rank)
                        }
                    };
                    if best.is_none_or(|b| score < b.score) {
                        best = Some(Choice {
                            index,
                            slot,
                            placed: Placed { id, rect, rotated },
                            score,
                        });
                    }
                    // Slicing keeps the requested orientation when both
                    // orientations fit. A turn is still tried on failure.
                    if p.slicing() {
                        break;
                    }
                }
            }
        }
        best
    }

    fn joint_trial(&mut self, p: &Problem, target: usize, rule: Rule) -> Option<Layout> {
        let board = p.board;
        let mut layout = Layout::default();
        self.order.clear();
        self.order.extend(0..p.parts.len());
        let mut adjacent = Vec::new();
        let mut remaining = p.parts.iter().map(|q| area(q.w, q.h)).sum::<u64>();
        let capacity = area(board.w, board.h);
        while !self.order.is_empty() && layout.ends.len() < target {
            if remaining > capacity * (target - layout.ends.len()) as u64 {
                return None;
            }
            let start = layout.placed.len();
            self.free.clear();
            self.free.push(Rect {
                x: 0,
                y: 0,
                right: board.w,
                bottom: board.h,
            });
            while !self.order.is_empty() && !self.free.is_empty() {
                let Some(chosen) =
                    self.joint_choice(p, rule, &layout.placed[start..], &mut adjacent)
                else {
                    break;
                };
                let r = chosen.placed.rect;
                remaining -= r.area();
                layout.placed.push(chosen.placed);
                if p.slicing() {
                    self.order.remove(chosen.index);
                    let space = self.free.remove(chosen.slot);
                    let horizontal = if matches!(rule, Rule::ShortLongAxis) {
                        space.width() > space.height()
                    } else {
                        space.right - r.right <= space.bottom - r.bottom
                    };
                    self.free.extend(
                        super::offcuts(space, r, horizontal)
                            .into_iter()
                            .rev()
                            .flatten(),
                    );
                } else {
                    self.order.swap_remove(chosen.index);
                    self.split_maximal(r);
                }
            }
            if layout.placed.len() == start || self.budget == 0 {
                return None;
            }
            layout.ends.push(layout.placed.len());
        }
        self.order.is_empty().then_some(layout)
    }
}

pub(in crate::packing) fn find(problem: &Problem, target: usize) -> Option<Layout> {
    use Rule::*;
    let n = problem.parts.len();
    if !(14..=128).contains(&n) || target < 2 || !matches!(problem.goal, Goal::Sheet { .. }) {
        return None;
    }
    let rules: &[Rule] = if problem.slicing() {
        &[ShortRemainder, AreaRemainder, ShortLongAxis, LongRemainder]
    } else {
        &[Contact, LongSide, ContactArea]
    };
    // A single work allowance shared across all the rules. Exhaustion
    // drops the incomplete proposal, keeping the previous winner.
    let mut work = Search::new(n, 1_600_000);
    for &rule in rules {
        if let Some(full) = work.joint_trial(problem, target, rule) {
            return Some(full);
        }
        if work.budget == 0 {
            break;
        }
    }
    None
}
