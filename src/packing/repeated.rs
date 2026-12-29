//! Solve a smaller order and repeat its cutting pattern when all shape
//! counts share a factor. Each copy gets its own original instance IDs.
//! Never exchange fixed-orientation parts for rotatable ones.
use super::{
    area, search, slicing, solve, transfer, CutQuality, Effort, Goal, Layout, Part, Placed,
    Problem, Rect, Score,
};

fn key(a: Part) -> (u32, u32, bool) {
    if a.rotate && a.w > a.h {
        (a.h, a.w, true)
    } else {
        (a.w, a.h, a.rotate)
    }
}

// One part per sheet supplies a feasible starting point for the small
// problem. The expanded layout must still fit the original inventory.
fn singletons(p: &Problem) -> Option<Layout> {
    let mut out = Layout::default();
    for (id, part) in p.parts.iter().enumerate() {
        let rotated = part.w > p.board.w || part.h > p.board.h;
        let (right, bottom) = if rotated {
            (part.h, part.w)
        } else {
            (part.w, part.h)
        };
        if (rotated && !part.rotate) || right > p.board.w || bottom > p.board.h {
            return None;
        }
        out.placed.push(Placed {
            id,
            rect: Rect {
                x: 0,
                y: 0,
                right,
                bottom,
            },
            rotated,
        });
        out.ends.push(out.placed.len());
    }
    Some(out)
}

fn pattern(p: &Problem, target: usize, quality: CutQuality) -> Option<Layout> {
    let effort = if quality == CutQuality::Max {
        Effort {
            quality,
            base: 64,
            extra: 640,
            local_trials: 32,
            explore: true,
            probes: 1_300_000,
        }
    } else {
        Effort {
            quality: CutQuality::Fast,
            base: 16,
            extra: 36,
            local_trials: 4,
            explore: true,
            probes: 120_000,
        }
    };
    let mut budget = effort.probes;
    let mut found = solve(p, &singletons(p)?, false, effort, &mut budget)?;
    if matches!(p.goal, Goal::Film { .. }) {
        if let Some(better) = search::target_marks(p, &found) {
            found = better;
        }
        if let Some(better) = slicing::repack(p, &found, quality) {
            found = better;
        }
    }
    if found.ends.len() > target {
        return None;
    }
    found.compact_sheet(p);
    Some(transfer::shorten(p, &found).unwrap_or(found))
}

fn expand(p: &Problem, ids: &[usize], found: &Layout, copies: usize) -> Layout {
    let mut out = Layout::default();
    for j in 0..copies {
        for row in found.sheets() {
            for a in row {
                let first = copies * a.id;
                let id = ids[first + j];
                let reversed = p.parts[ids[first]].w != p.parts[id].w;
                out.placed.push(Placed {
                    id,
                    rotated: a.rotated ^ reversed,
                    rect: a.rect,
                });
            }
            out.ends.push(out.placed.len());
        }
    }
    out
}

pub(super) fn improve(p: &Problem, old: &Layout, quality: CutQuality) -> Option<Layout> {
    let n = p.parts.len();
    let count = old.ends.len();
    if old.placed.len() != n || !(6..=192).contains(&n) || !(2..=32).contains(&count) {
        return None;
    }
    let film = matches!(p.goal, Goal::Film { .. });
    let allowed = if film { count } else { count - 1 };
    let mut tries = 2;
    let mut ids = Vec::new();
    for copies in (2..=allowed.min(8)).rev() {
        if crate::admission::cancelled() {
            return None;
        }
        if !n.is_multiple_of(copies) || !(3..=48).contains(&(n / copies)) {
            continue;
        }
        if ids.is_empty() {
            ids.extend(0..n);
            ids.sort_by_key(|&i| key(p.parts[i]));
        }
        let groups = ids.chunks_exact(copies);
        if groups
            .clone()
            .any(|g| key(p.parts[g[0]]) != key(p.parts[g[copies - 1]]))
        {
            continue;
        }
        let parts = groups.map(|g| p.parts[g[0]]).collect::<Vec<_>>();
        let target = allowed / copies;
        // The circular corners of the half-gap envelope save less
        // area than a quarter of the square of the full gap.
        let board = p.board;
        let saving = if p.slicing() {
            0
        } else {
            area(board.gap, board.gap).div_ceil(4)
        };
        let needed = parts.iter().map(|a| area(a.w, a.h) - saving).sum::<u64>();
        if needed > area(board.w, board.h) * target as u64 {
            continue;
        }
        let small = Problem {
            board,
            goal: p.goal,
            parts,
            source: Vec::new(),
            transpose: p.transpose,
        };
        if let Some(found) = pattern(&small, target, quality) {
            let out = expand(p, &ids, &found, copies);
            let mut scratch = Vec::new();
            let before = Score::measure(p, old, &mut scratch);
            let after = Score::measure(p, &out, &mut scratch);
            if after.marks <= before.marks && after.eligible(before, &p.goal, false) {
                return Some(out);
            }
        }
        tries -= 1;
        if tries == 0 {
            break;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packing::Board;

    fn order() -> Problem<'static> {
        let mut parts = vec![
            Part {
                w: 2,
                h: 4,
                rotate: false
            };
            4
        ];
        parts.insert(
            0,
            Part {
                w: 6,
                h: 4,
                rotate: true,
            },
        );
        parts.insert(
            3,
            Part {
                w: 4,
                h: 6,
                rotate: true,
            },
        );
        Problem {
            board: Board {
                w: 10,
                h: 4,
                gap: 0,
            },
            goal: Goal::Sheet {
                slicing: true,
                protect_lead: true,
            },
            parts,
            source: Vec::new(),
            transpose: false,
        }
    }

    #[test]
    fn restores_the_ids_and_orientations_of_each_pattern_copy() {
        let p = order();
        let old = singletons(&p).unwrap();
        for quality in [CutQuality::Fast, CutQuality::Balanced, CutQuality::Max] {
            let out = improve(&p, &old, quality).unwrap();
            assert_eq!(out.ends, [3, 6]);
            let mut seen = [false; 6];
            for group in out.sheets() {
                for (i, a) in group.iter().enumerate() {
                    assert!(!std::mem::replace(&mut seen[a.id], true));
                    assert_eq!(a.rotated, a.id == 3);
                    assert_eq!(a.rect.height(), 4);
                    assert!(a.rect.right <= 10 && a.rect.bottom <= 4);
                    assert!(group[..i].iter().all(|b| !a.rect.intersects(b.rect)));
                }
            }
            assert!(seen.into_iter().all(|s| s));
            assert!(improve(&p, &out, quality).is_none());
        }
    }

    #[test]
    fn never_pairs_fixed_and_rotatable_pieces_or_drops_a_remainder() {
        let mut p = order();
        let mut old = singletons(&p).unwrap();
        p.parts[0].rotate = false;
        assert!(improve(&p, &old, CutQuality::Max).is_none());
        p.parts[0].rotate = true;
        old.placed.pop();
        old.ends.pop();
        assert!(improve(&p, &old, CutQuality::Max).is_none());
    }
}
