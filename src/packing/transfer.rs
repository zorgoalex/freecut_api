//! Reposition a piece after closing the gap left by its removal.
//! For film we can also exchange two pieces across loads.
pub(super) mod sheets;

use super::{offcuts, Board, FilmMeter, Goal, Layout, Part, Placed, Problem, Rect, Score, SCALE};

const MAX_ROW: usize = 32;

#[derive(Clone, Copy)]
enum Side {
    Keep,
    Left,
    Mirrored,
}

struct Opening {
    load: usize,
    piece: Placed,
    rest: Vec<Placed>,
    end: u32,
}

fn end(row: &[Placed]) -> u32 {
    row.iter().map(|pos| pos.rect.bottom).max().unwrap_or(0)
}

fn transpose(rows: &mut [Vec<Placed>]) {
    for row in rows {
        swap_axes(row);
    }
}

fn swap_axes(row: &mut [Placed]) {
    for pos in row {
        let r = &mut pos.rect;
        std::mem::swap(&mut r.x, &mut r.y);
        std::mem::swap(&mut r.bottom, &mut r.right);
    }
}

// Coordinates include a trailing gap. Feed runs along positive Y in
// this pass, independent of the direction selected by the request.
struct Table<'a> {
    board: Board,
    parts: &'a [Part],
    budget: usize,
    sites: Vec<u32>,
    stops: Vec<(u32, u32)>,
}

impl Table<'_> {
    fn openings(&mut self, loads: &[Vec<Placed>], side: Side) -> Vec<Opening> {
        let mut cuts = Vec::new();
        let mut order = Vec::new();
        let gap = self.board.gap;
        for (load, row) in loads.iter().enumerate() {
            if row.len() > MAX_ROW {
                continue;
            }
            for (j, &piece) in row.iter().enumerate() {
                let mut rest = row.clone();
                rest.remove(j);
                self.budget = self.budget.saturating_sub(1 + rest.len() * rest.len());
                if self.budget == 0 {
                    return cuts;
                }
                order.clear();
                order.extend(0..rest.len());
                if !offcuts::slide(&mut rest, &mut order, false, gap) {
                    continue;
                }
                if !matches!(side, Side::Keep) {
                    if matches!(side, Side::Mirrored) {
                        // Move positions to the opposite side without
                        // flipping a part or changing its grain.
                        for pos in &mut rest {
                            let x = self.board.w - pos.rect.right;
                            pos.rect.right = self.board.w - pos.rect.x;
                            pos.rect.x = x;
                        }
                    }
                    if !offcuts::slide(&mut rest, &mut order, true, gap)
                        || !offcuts::slide(&mut rest, &mut order, false, gap)
                    {
                        continue;
                    }
                }
                cuts.push(Opening {
                    load,
                    piece,
                    end: end(&rest),
                    rest,
                });
            }
        }
        cuts
    }

    // At fixed x each neighbour forbids an interval of y values.
    // Sweep their lower endpoints to find the first legal position.
    fn place(&mut self, row: &[Placed], piece: Placed) -> Option<Placed> {
        let mut winner = None;
        let old = piece.rect;
        let mut limit = self.board.h;
        for flip in [false, true] {
            if flip && (!self.parts[piece.id].rotate || old.width() == old.height()) {
                continue;
            }
            let (w, h) = if flip {
                (old.height(), old.width())
            } else {
                (old.width(), old.height())
            };
            if w > self.board.w || h > limit {
                continue;
            }
            let right = self.board.w - w;
            self.sites.clear();
            self.sites.extend([0, right]);
            for pos in row {
                let r = pos.rect;
                self.sites.extend([
                    r.x,
                    r.right,
                    r.x.saturating_sub(w),
                    r.right.saturating_sub(w),
                ]);
            }
            self.sites.sort_unstable();
            self.sites.dedup();
            for &x in &self.sites {
                if x > right {
                    break;
                }
                self.budget = self.budget.saturating_sub(1 + row.len());
                if self.budget == 0 {
                    return winner;
                }
                self.stops.clear();
                for pos in row {
                    let r = pos.rect;
                    if x >= r.right || r.x >= x + w {
                        continue;
                    }
                    // The same relief at either end permits diagonal
                    // contact, rounded toward the safe side in microns.
                    let overlap = (x + w - r.x).min(r.right - x);
                    let edge = offcuts::stop_at(r.bottom, overlap, self.board.gap);
                    self.stops.push((r.y + (r.bottom - edge), edge));
                }
                self.stops.sort_unstable();
                let mut y = 0;
                for &(top, edge) in &self.stops {
                    if y + h <= top {
                        break;
                    }
                    y = y.max(edge);
                }
                if y + h <= limit {
                    winner = Some(Placed {
                        id: piece.id,
                        rotated: piece.rotated ^ flip,
                        rect: Rect {
                            x,
                            y,
                            right: x + w,
                            bottom: y + h,
                        },
                    });
                    limit = y + h - 1;
                    if y == 0 {
                        break;
                    }
                }
            }
        }
        winner
    }

    fn improve(&mut self, loads: &mut Vec<Vec<Placed>>, side: Side, meter: &FilmMeter) -> bool {
        let cuts = self.openings(loads, side);
        let ends = loads.iter().map(|row| end(row)).collect::<Vec<_>>();
        let gap = self.board.gap;
        let parts = self.parts;
        let lower = |p: Placed| {
            if parts[p.id].rotate {
                p.rect.width().min(p.rect.height())
            } else {
                p.rect.height()
            }
        };
        let price = |v: u32| {
            if v == 0 {
                return (0, 0);
            }
            let d = v - gap;
            (meter.marks_passed(d as f64 / SCALE) as i32, i64::from(d))
        };
        // Same-load moves affect just b. Otherwise a can be emptied.
        let delta = |i: usize, j: usize, a: u32, b: u32| {
            let (old_m, old_d) = price(ends[j]);
            let (new_m, new_d) = price(b);
            if i == j {
                return (true, new_m - old_m, new_d - old_d);
            }
            let (m1, d1) = price(ends[i]);
            let (m2, d2) = price(a);
            (a > 0, new_m - old_m + m2 - m1, new_d - old_d + d2 - d1)
        };
        let mut best = (true, 0, 0);
        let mut choice = None;
        'moves: for a in &cuts {
            let i = a.load;
            if a.end >= ends[i] {
                continue;
            }
            for (j, row) in loads.iter().enumerate() {
                if self.budget == 0 {
                    break 'moves;
                }
                let (prior, room) = if i == j {
                    (a.end, &a.rest)
                } else {
                    (ends[j], row)
                };
                if room.len() >= MAX_ROW || delta(i, j, a.end, prior.max(lower(a.piece))) >= best {
                    continue;
                }
                let Some(pos) = self.place(room, a.piece) else {
                    continue;
                };
                let key = delta(i, j, a.end, prior.max(pos.rect.bottom));
                if key < best && key.1 <= 0 {
                    best = key;
                    let mut right = room.clone();
                    right.push(pos);
                    choice = Some((i, j, a.rest.clone(), right));
                }
            }
        }
        'pairs: for (k, a) in cuts.iter().enumerate() {
            let i = a.load;
            for b in &cuts[..k] {
                if self.budget == 0 {
                    break 'pairs;
                }
                self.budget -= 1;
                let j = b.load;
                if i == j || (a.end >= ends[i] && b.end >= ends[j]) {
                    continue;
                }
                if delta(i, j, a.end.max(lower(b.piece)), b.end.max(lower(a.piece))) >= best {
                    continue;
                }
                let Some(pos) = self.place(&a.rest, b.piece) else {
                    continue;
                };
                let Some(other) = self.place(&b.rest, a.piece) else {
                    continue;
                };
                let key = delta(
                    i,
                    j,
                    a.end.max(pos.rect.bottom),
                    b.end.max(other.rect.bottom),
                );
                if key < best && key.1 <= 0 {
                    best = key;
                    let mut left = a.rest.clone();
                    left.push(pos);
                    let mut right = b.rest.clone();
                    right.push(other);
                    choice = Some((i, j, left, right));
                }
            }
        }
        let Some((i, j, left, right)) = choice else {
            return false;
        };
        loads[j] = right;
        if i != j {
            if left.is_empty() {
                loads.remove(i);
            } else {
                loads[i] = left;
            }
        }
        true
    }
}

pub(super) fn shorten(p: &Problem, current: &Layout) -> Option<Layout> {
    let Goal::Film { meter, along_x } = &p.goal else {
        return None;
    };
    if !(1..=32).contains(&current.ends.len()) || !(2..=128).contains(&current.placed.len()) {
        return None;
    }
    let mut board = p.board;
    let mut rows = current.sheets().map(<[_]>::to_vec).collect::<Vec<_>>();
    if *along_x {
        transpose(&mut rows);
        std::mem::swap(&mut board.w, &mut board.h);
    }
    let mut table = Table {
        board,
        parts: &p.parts,
        budget: 0,
        sites: Vec::new(),
        stops: Vec::new(),
    };
    let mut changed = false;
    // Keep an independent allowance for each way of closing the space
    // left by the removed piece. Continue from the current better plan.
    for side in [Side::Mirrored, Side::Keep, Side::Left] {
        table.budget = 180_000;
        for _ in 0..6 {
            if crate::admission::cancelled() {
                return None;
            }
            if !table.improve(&mut rows, side, meter) {
                break;
            }
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    if *along_x {
        transpose(&mut rows);
    }
    let mut out = Layout::default();
    for row in rows {
        out.placed.extend(row);
        out.ends.push(out.placed.len());
    }
    let mut scratch = Vec::new();
    let before = Score::measure(p, current, &mut scratch);
    let after = Score::measure(p, &out, &mut scratch);
    (after.marks <= before.marks && after.eligible(before, &p.goal, false)).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Trim;

    fn positioned(id: usize, x: u32, y: u32, w: u32, h: u32) -> Placed {
        Placed {
            id,
            rotated: false,
            rect: Rect {
                x,
                y,
                right: x + w,
                bottom: y + h,
            },
        }
    }

    #[test]
    fn exact_diagonal_gap_is_legal_but_one_micron_less_is_not() {
        let parts = [
            Part {
                w: 10,
                h: 9,
                rotate: false,
            },
            Part {
                w: 9,
                h: 10,
                rotate: false,
            },
        ];
        let mut table = Table {
            board: Board {
                w: 17,
                h: 18,
                gap: 5,
            },
            parts: &parts,
            budget: 512,
            sites: Vec::new(),
            stops: Vec::new(),
        };
        let row = [positioned(0, 0, 0, 10, 9)];
        let item = positioned(1, 0, 0, 9, 10);
        let placed = table.place(&row, item).unwrap();
        assert_eq!((placed.rect.x, placed.rect.y), (8, 8)); // 3² + 4² = 5²
        table.board.h -= 1;
        assert!(table.place(&row, item).is_none());
        table.board.h += 1;
        table.budget = 0;
        assert!(table.place(&row, item).is_none());
    }

    fn two_loads(along_x: bool, blocked: bool) -> (Problem<'static>, Layout) {
        let trim = Trim {
            left: 0.,
            right: 0.,
            top: 0.,
            bottom: 0.,
        };
        let mut rows = vec![
            vec![
                positioned(0, 0, 0, 700_000, 1_500_000),
                positioned(1, 0, 1_500_000, 400_000, 650_000),
            ],
            vec![positioned(2, 0, 0, 600_000, 1_600_000)],
        ];
        if blocked {
            rows[1].push(positioned(3, 600_000, 0, 300_000, 1_400_000));
        }
        let mut board = Board {
            w: 1_000_000,
            h: 2_800_000,
            gap: 0,
        };
        if along_x {
            transpose(&mut rows);
            std::mem::swap(&mut board.w, &mut board.h);
        }
        let placed = rows.into_iter().flatten().collect::<Vec<_>>();
        let problem = Problem {
            board,
            parts: placed
                .iter()
                .map(|pos| Part {
                    w: pos.rect.width(),
                    h: pos.rect.height(),
                    rotate: false,
                })
                .collect(),
            goal: Goal::Film {
                along_x,
                meter: FilmMeter::new(board.w as f64 / SCALE, board.h as f64 / SCALE, trim),
            },
            transpose: false,
            source: Vec::new(),
        };
        (
            problem,
            Layout {
                ends: vec![2, placed.len()],
                placed,
            },
        )
    }

    fn two_sheets(slicing: bool) -> (Problem<'static>, Layout) {
        let placed = vec![
            positioned(0, 0, 0, 750_000, 600_000),
            positioned(1, 0, 0, 600_000, 700_000),
            positioned(2, 600_000, 0, 250_000, 400_000),
        ];
        let p = Problem {
            board: Board {
                w: 1_000_000,
                h: 1_000_000,
                gap: 0,
            },
            parts: placed
                .iter()
                .map(|pos| Part {
                    w: pos.rect.width(),
                    h: pos.rect.height(),
                    rotate: false,
                })
                .collect(),
            goal: Goal::Sheet {
                slicing,
                protect_lead: true,
            },
            transpose: false,
            source: Vec::new(),
        };
        (
            p,
            Layout {
                ends: vec![1, 3],
                placed,
            },
        )
    }

    #[test]
    fn filling_the_first_sheet_opens_a_contiguous_offcut_on_the_second() {
        use crate::packing::CutQuality;
        for slicing in [false, true] {
            let (mut p, old) = two_sheets(slicing);
            for turned in [false, true] {
                let mut original = old.clone();
                if turned {
                    swap_axes(&mut original.placed);
                    for part in &mut p.parts {
                        std::mem::swap(&mut part.w, &mut part.h);
                    }
                }
                let new = sheets::improve(&p, &original, CutQuality::Max).unwrap();
                let mut scratch = Vec::new();
                let a = Score::measure(&p, &original, &mut scratch);
                let b = Score::measure(&p, &new, &mut scratch);
                assert_eq!(b.sheets, 2);
                assert_eq!(b.corner - a.corner, 100_000_000_000);
                assert_eq!(a.bbox - b.bbox, 25_000_000_000);
                assert_eq!(a.min_used - b.min_used, 30_000_000_000);
                assert!(b.keeps_offcuts(a));
                assert!(new.placed.iter().all(|pos| !pos.rotated
                    && pos.rect.width() == p.parts[pos.id].w
                    && pos.rect.height() == p.parts[pos.id].h));
            }
        }
    }

    #[test]
    fn moving_the_last_piece_removes_the_sheet_and_respects_the_quick_tier() {
        use crate::packing::CutQuality;
        let (mut p, mut old) = two_sheets(true);
        old.placed.remove(1);
        old.ends = vec![1, 2];
        old.placed[1].rect.x = 0;
        old.placed[1].rect.right = 250_000;
        old.placed[1].id = 1;
        p.parts.remove(1);
        assert!(sheets::improve(&p, &old, CutQuality::Fast).is_none());
        let new = sheets::improve(&p, &old, CutQuality::Balanced).unwrap();
        assert_eq!(new.ends, [2]);
        assert_ne!(new.placed[0].id, new.placed[1].id);
        assert!(!new.placed[0].rect.intersects(new.placed[1].rect));
        p.goal = Goal::Feed { explicit: true };
        assert!(sheets::improve(&p, &old, CutQuality::Max).is_none());
    }

    #[test]
    fn moving_or_swapping_a_piece_saves_a_mark_on_both_axes() {
        for along_x in [false, true] {
            for blocked in [false, true] {
                let (p, old) = two_loads(along_x, blocked);
                assert_eq!(Score::measure(&p, &old, &mut Vec::new()).marks, 3);
                let new = shorten(&p, &old).unwrap();
                let score = Score::measure(&p, &new, &mut Vec::new());
                assert_eq!((score.sheets, score.marks, score.feed), (2, 2, 3_100_000));
                let mut ids = Vec::new();
                for row in new.sheets() {
                    for (i, pos) in row.iter().enumerate() {
                        assert!(!pos.rotated);
                        assert_eq!(pos.rect.width(), p.parts[pos.id].w);
                        assert_eq!(pos.rect.height(), p.parts[pos.id].h);
                        assert!(row[..i]
                            .iter()
                            .all(|other| !pos.rect.intersects(other.rect)));
                        ids.push(pos.id);
                    }
                }
                ids.sort_unstable();
                assert_eq!(ids, (0..p.parts.len()).collect::<Vec<_>>());
                assert!(shorten(&p, &new).is_none());
            }
        }
    }

    #[test]
    fn a_single_piece_can_leave_a_load_without_losing_its_identity() {
        let (mut p, mut old) = two_loads(false, false);
        p.parts.truncate(2);
        p.parts[1].w = 300_000;
        old.placed.truncate(2);
        old.placed[1] = positioned(1, 0, 0, 300_000, 650_000);
        old.ends = vec![1, 2];
        let one = shorten(&p, &old).unwrap();
        assert_eq!(one.ends, vec![2]);
        assert_ne!(one.placed[0].id, one.placed[1].id);
        assert!(!one.placed[0].rect.intersects(one.placed[1].rect));
        assert_eq!(Score::measure(&p, &one, &mut Vec::new()).feed, 1_500_000);

        old.ends = vec![2];
        old.placed[1] = positioned(1, 0, 1_500_000, 300_000, 650_000);
        let compact = shorten(&p, &old).unwrap();
        assert_eq!(
            Score::measure(&p, &compact, &mut Vec::new()).feed,
            1_500_000
        );
    }

    #[test]
    fn transfers_do_not_apply_to_standard_loads_or_sheets() {
        let (mut p, old) = two_loads(false, true);
        for goal in [
            Goal::Feed { explicit: true },
            Goal::Feed { explicit: false },
            Goal::Sheet {
                slicing: false,
                protect_lead: false,
            },
        ] {
            p.goal = goal;
            assert!(shorten(&p, &old).is_none());
        }
    }
}
