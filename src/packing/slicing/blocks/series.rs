//! Finish dense batches with a small number of full sheets or vacuum
//! loads. For film the loads may stop at different tariff marks, so
//! each subtree needs to fit the particular load assigned to it.
use super::{area, reconstruct, Board, Entry, Forest, Group, Layout, Part, Rule, Sides, Target};
use crate::packing::{bounds, units, CutQuality, Goal, Problem, Score};

/// Try a subset of the remaining blocks for the shortest load. The
/// last load must take every remaining block. Each frontier contains
/// all undominated shapes of its subset, ordered by increasing width.
fn assign(
    table: &[Entry],
    index: &[usize],
    left: usize,
    limits: &[Board],
    chosen: &mut Vec<(usize, usize)>,
    budget: &mut usize,
) -> Option<bool> {
    let Some((limit, tail)) = limits.split_first() else {
        return Some(left == 0);
    };
    let mut mask = left;
    while mask != 0 {
        let state = index[mask];
        let shapes = &table[state].single;
        *budget = budget.checked_sub(1 + shapes.len())?;
        if let Some(cut) = shapes.iter().position(|s| s.w <= limit.w && s.h <= limit.h) {
            chosen.push((state, cut));
            if assign(table, index, left ^ mask, tail, chosen, budget)? {
                return Some(true);
            }
            chosen.pop();
        }
        if tail.is_empty() {
            break;
        }
        mask = (mask - 1) & left;
    }
    Some(false)
}

fn pack(parts: &[Part], limits: &[Board], slack: u64, rule: Rule, roots: usize) -> Option<Layout> {
    let board = *limits.last()?;
    let mut forest = Forest::new(parts, board, slack);
    forest.sides = Some((
        Sides::new(parts, board.w, false),
        Sides::new(parts, board.h, true),
    ));
    forest.coalesce(rule, roots, slack)?;
    let super::Assignment::Frontiers(index) = forest.subsets(Target::Series)? else {
        return None;
    };
    let mut chosen = Vec::with_capacity(limits.len());
    if !assign(
        &forest.table,
        &index,
        index.len() - 1,
        limits,
        &mut chosen,
        &mut forest.budget,
    )? {
        return None;
    }
    let mut groups = parts
        .iter()
        .enumerate()
        .map(|(i, &p)| Group::new(p, i))
        .collect::<Vec<_>>();
    let mut out = Layout::default();
    for cut in chosen {
        reconstruct(&forest.table, &mut groups, cut, 0, 0, &mut out);
        out.ends.push(out.placed.len());
    }
    Some(out)
}

struct Stops {
    lengths: [u32; 3],
    counts: [usize; 3],
    along_x: bool,
}

pub(in crate::packing) fn repack(p: &Problem, old: &Layout, quality: CutQuality) -> Option<Layout> {
    if quality == CutQuality::Fast && matches!(p.goal, Goal::Sheet { .. })
        || !(2..=6).contains(&old.ends.len())
        || !(9..=40).contains(&p.parts.len())
        || old.placed.len() != p.parts.len()
    {
        return None;
    }
    let mut scratch = Vec::new();
    let initial = Score::measure(p, old, &mut scratch);
    let used = p.parts.iter().map(|s| area(s.w, s.h)).sum::<u64>();
    let mut pending = Vec::new();
    let attempt = |limits: &[Board], stops: Option<Stops>| -> Option<Layout> {
        let capacity = limits.iter().map(|b| area(b.w, b.h)).sum::<u64>();
        // Allow only a small fraction of waste. With more slack the
        // earlier construction and contour passes have more freedom.
        if used > capacity || used * 10 < capacity * 9 {
            return None;
        }
        // These are necessary conditions for this padded construction
        // only. Other passes can still use diagonal clearances.
        if let Some(stops) = stops {
            let mut options = vec![stops.counts];
            bounds::filter_lengths(
                &p.parts,
                p.board,
                stops.along_x,
                stops.lengths,
                &mut options,
            );
            if options.is_empty() {
                return None;
            }
        } else if bounds::sheet_bound(&p.parts, p.board, limits.len() + 1) > limits.len()
            || bounds::cannot_reduce(&p.parts, p.board, limits.len())
        {
            return None;
        }
        let depth = if quality == CutQuality::Max { 11 } else { 9 };
        for (rule, roots) in [
            (Rule::Slender, 9),
            (Rule::LocalLoss, depth),
            (Rule::Incremental, depth),
        ] {
            if crate::admission::cancelled() {
                return None;
            }
            if let Some(found) = pack(&p.parts, limits, capacity - used, rule, roots) {
                let score = Score::measure(p, &found, &mut scratch);
                if score.marks <= initial.marks && score.eligible(initial, &p.goal, false) {
                    return Some(found);
                }
            }
            // All blocks were individual pieces. Another grouping rule
            // would traverse exactly the same subsets.
            if p.parts.len() <= roots {
                break;
            }
        }
        pending.push((limits.to_vec(), capacity - used));
        None
    };
    if let Some(found) = try_lengths(p, initial, attempt) {
        return Some(found);
    }
    // Keep the earlier solutions intact. Retry only length combinations
    // that passed the bounds but defeated all three greedy groupings.
    for (limits, waste) in pending {
        if let Some(found) = super::patterns::pack(p, &limits, waste, quality) {
            let score = Score::measure(p, &found, &mut scratch);
            if score.marks <= initial.marks && score.eligible(initial, &p.goal, false) {
                return Some(found);
            }
        }
    }
    None
}

fn try_lengths(
    p: &Problem,
    initial: Score,
    mut attempt: impl FnMut(&[Board], Option<Stops>) -> Option<Layout>,
) -> Option<Layout> {
    let count = initial.sheets;
    if count > 2 {
        if let Some(found) = attempt(&vec![p.board; count - 1], None) {
            return Some(found);
        }
    }
    let Goal::Film { meter, along_x } = &p.goal else {
        return None;
    };
    let target = initial.marks.checked_sub(1)?;
    let [a, b] = meter.lengths_before_marks();
    let full = if *along_x { p.board.w } else { p.board.h };
    let stop = |s| units(s).map(|d| full.min(d + p.board.gap));
    let lengths = [stop(a)?, stop(b)?, full];
    let mut limits = Vec::with_capacity(count);
    for two in (target.saturating_sub(count)..=target / 2).rev() {
        let one = target - 2 * two;
        limits.clear();
        let counts = [count - one - two, one, two];
        for (end, copies) in lengths.into_iter().zip(counts) {
            let mut board = p.board;
            let length = if *along_x { &mut board.w } else { &mut board.h };
            *length = end;
            limits.extend(std::iter::repeat_n(board, copies));
        }
        let stops = Stops {
            lengths,
            counts,
            along_x: *along_x,
        };
        if let Some(found) = attempt(&limits, Some(stops)) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Trim;
    use crate::packing::{Placed, Rect};
    use crate::vacuum::FilmMeter;

    fn columns(
        board: Board,
        w: u32,
        heights: &[u32],
        count: usize,
        goal: Goal,
    ) -> (Problem<'static>, Layout) {
        let mut layout = Layout::default();
        let mut parts = Vec::new();
        for (i, &h) in heights.iter().enumerate() {
            let x = w * (i % count) as u32;
            parts.push(Part {
                w,
                h,
                rotate: false,
            });
            layout.placed.push(Placed {
                id: i,
                rotated: false,
                rect: Rect {
                    x,
                    y: 0,
                    right: x + w,
                    bottom: h,
                },
            });
            if (i + 1).is_multiple_of(count) {
                layout.ends.push(i + 1);
            }
        }
        let p = Problem {
            board,
            parts,
            goal,
            source: Vec::new(),
            transpose: false,
        };
        (p, layout)
    }

    #[test]
    fn short_and_long_loads_keep_the_gap_and_end_exactly_at_the_marks() {
        for along_x in [false, true] {
            let board = Board {
                w: 1_005_000,
                h: 2_805_000,
                gap: 5_000,
            };
            let trim = Trim {
                left: 0.,
                top: 0.,
                right: 0.,
                bottom: 0.,
            };
            let meter = if along_x {
                FilmMeter::new(2800., 1000., trim)
            } else {
                FilmMeter::new(1000., 2800., trim)
            };
            let short = 805_000;
            let long = 1_805_000;
            let (mut p, mut old) = columns(
                board,
                201_000,
                &[
                    long, short, short, short, short, short, long, long, long, long,
                ],
                5,
                Goal::Film { meter, along_x },
            );
            if along_x {
                std::mem::swap(&mut p.board.w, &mut p.board.h);
                for a in &mut p.parts {
                    std::mem::swap(&mut a.w, &mut a.h);
                }
                for a in &mut old.placed {
                    std::mem::swap(&mut a.rect.x, &mut a.rect.y);
                    std::mem::swap(&mut a.rect.right, &mut a.rect.bottom);
                }
            }
            assert_eq!(Score::measure(&p, &old, &mut Vec::new()).marks, 2);
            let better = repack(&p, &old, CutQuality::Max).unwrap();
            let score = Score::measure(&p, &better, &mut Vec::new());
            assert_eq!((score.sheets, score.marks, score.feed), (2, 1, 2_600_000));
            assert!(better.placed.iter().all(|pos| !pos.rotated));
            for sheet in better.sheets() {
                for (i, a) in sheet.iter().enumerate() {
                    assert!(sheet[..i].iter().all(|b| !a.rect.intersects(b.rect)));
                }
            }
        }
    }

    #[test]
    fn reconstructs_three_full_sheets_including_each_copy_once() {
        let board = Board {
            w: 1_000_000,
            h: 2_000_000,
            gap: 0,
        };
        let goal = Goal::Sheet {
            slicing: true,
            protect_lead: true,
        };
        let (p, old) = columns(board, 250_000, &[2_000_000; 12], 3, goal);
        assert!(repack(&p, &old, CutQuality::Fast).is_none());
        let balanced = repack(&p, &old, CutQuality::Balanced).unwrap();
        assert_eq!(balanced.ends, [4, 8, 12]);
        let new = repack(&p, &old, CutQuality::Max).unwrap();
        assert_eq!(new.ends, [4, 8, 12]);
        let mut ids = new.placed.iter().map(|pos| pos.id).collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, (0..12).collect::<Vec<_>>());
        assert!(repack(&p, &new, CutQuality::Max).is_none());
    }

    #[test]
    fn alternative_trees_cover_each_instance_once_at_both_feed_axes() {
        for along_x in [false, true] {
            let board = Board {
                w: 1_005_000,
                h: 1_805_000,
                gap: 5_000,
            };
            let goal = Goal::Sheet {
                slicing: true,
                protect_lead: true,
            };
            let mut short = Board {
                h: 805_000,
                ..board
            };
            let mut heights = [board.h; 10];
            heights[..5].fill(short.h);
            let (mut p, _) = columns(board, 201_000, &heights, 5, goal);
            if along_x {
                std::mem::swap(&mut p.board.w, &mut p.board.h);
                std::mem::swap(&mut short.w, &mut short.h);
                for part in &mut p.parts {
                    std::mem::swap(&mut part.w, &mut part.h);
                }
            }
            // One instance fits only after turning it. All others must
            // keep their orientation, including the four equal copies.
            let last = p.parts.last_mut().unwrap();
            std::mem::swap(&mut last.w, &mut last.h);
            let boards = [short, p.board];
            assert!(super::super::patterns::pack(&p, &boards, 0, CutQuality::Max).is_none());
            p.parts[9].rotate = true;
            for quality in [CutQuality::Fast, CutQuality::Balanced, CutQuality::Max] {
                let found = super::super::patterns::pack(&p, &boards, 0, quality).unwrap();
                assert_eq!(found.ends, [5, 10]);
                let mut ids = Vec::new();
                for (group, b) in found.sheets().zip(boards.into_iter().rev()) {
                    for pos in group {
                        ids.push(pos.id);
                        assert_eq!(pos.rotated, pos.id == 9);
                        assert!(pos.rect.right <= b.w && pos.rect.bottom <= b.h);
                        assert_eq!(pos.rect.area(), area(p.parts[pos.id].w, p.parts[pos.id].h));
                    }
                    assert!(crate::packing::geometry::through_cuts(
                        &mut group.to_vec(),
                        &|pos, horizontal| {
                            let r = pos.rect;
                            if horizontal {
                                (r.y, r.bottom)
                            } else {
                                (r.x, r.right)
                            }
                        }
                    ));
                }
                ids.sort_unstable();
                assert_eq!(ids, (0..10).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn matched_edges_combine_two_dense_trees_with_mixed_rotation_locks() {
        // Synthetic divided sheets, input in half-millimetres. Neither
        // sorting by area nor committing to the least wasteful first
        // join reliably keeps the two full sheet patterns available.
        let board = Board {
            w: 4210,
            h: 5670,
            gap: 70,
        };
        let sizes = [
            (1222, 1278, false),
            (1993, 1188, true),
            (489, 2329, true),
            (2419, 695, true),
            (1141, 1292, false),
            (2314, 876, true),
            (1080, 1694, true),
            (1790, 1235, false),
            (1557, 1647, false),
            (2336, 1268, true),
            (1072, 1365, true),
            (2288, 558, false),
            (2021, 1378, true),
            (1008, 1636, true),
            (1399, 2144, true),
            (1566, 867, false),
            (1692, 1149, false),
            (1799, 669, true),
            (781, 1789, true),
            (2222, 1340, true),
            (1395, 893, false),
            (2426, 525, true),
        ];
        let parts = sizes
            .iter()
            .map(|&(w, h, rotate)| Part {
                w: w + board.gap,
                h: h + board.gap,
                rotate,
            })
            .collect();
        let p = Problem {
            board,
            parts,
            goal: Goal::Sheet {
                slicing: true,
                protect_lead: true,
            },
            source: Vec::new(),
            transpose: false,
        };
        let waste =
            2 * area(board.w, board.h) - p.parts.iter().map(|a| area(a.w, a.h)).sum::<u64>();
        let layout = super::super::patterns::pack(&p, &[board; 2], waste, CutQuality::Max).unwrap();
        assert_eq!(layout.ends.len(), 2);
        let mut seen = [false; 22];
        for sheet in layout.sheets() {
            assert!(crate::packing::geometry::through_cuts(
                &mut sheet.to_vec(),
                &|pos, horizontal| {
                    let r = pos.rect;
                    if horizontal {
                        (r.y, r.bottom)
                    } else {
                        (r.x, r.right)
                    }
                }
            ));
            for pos in sheet {
                assert!(!std::mem::replace(&mut seen[pos.id], true));
                let a = p.parts[pos.id];
                let r = pos.rect;
                assert!(!pos.rotated || a.rotate);
                assert!(r.right <= board.w && r.bottom <= board.h);
                let dims = if pos.rotated { (a.h, a.w) } else { (a.w, a.h) };
                assert_eq!((r.width(), r.height()), dims);
            }
        }
        assert!(seen.into_iter().all(|v| v));
    }
}
