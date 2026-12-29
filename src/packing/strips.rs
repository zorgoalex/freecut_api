//! Reorder strips within one load. Put the tallest strips at the
//! left or the widest strips at the top. This can enlarge the corner
//! offcut without changing the members or orientation of any sheet.

use super::{offcuts, Board, Goal, Layout, Placed, Problem, Rect};
use std::cmp::Reverse;

fn translate(parts: &mut [Placed], from: (u32, u32), to: (u32, u32)) {
    for p in parts {
        let r = p.rect;
        p.rect = Rect {
            x: r.x - from.0 + to.0,
            y: r.y - from.1 + to.1,
            right: r.right - from.0 + to.0,
            bottom: r.bottom - from.1 + to.1,
        };
    }
}

// A strip is a connected component of the padded projections.
// A non-slicing group moves intact. Its internal diagonal clearances
// remain legal, and a complete gap separates consecutive strips.
fn arrange(parts: &mut [Placed], board: Board, vertical: bool) -> (u32, u32) {
    if parts.len() > 1 {
        for along_x in [vertical, !vertical] {
            let span = |p: &Placed| {
                let r = p.rect;
                if along_x {
                    (r.x, r.right)
                } else {
                    (r.y, r.bottom)
                }
            };
            parts.sort_unstable_by_key(|p| span(p).0);
            let mut first = 0;
            let mut end = 0;
            let mut strips = Vec::new();
            for (i, p) in parts.iter().enumerate() {
                let (lo, hi) = span(p);
                if i > 0 && lo >= end {
                    strips.push((first..i, 0, 0));
                    first = i;
                }
                end = end.max(hi);
            }
            if strips.is_empty() {
                continue;
            }
            strips.push((first..parts.len(), 0, 0));
            for (range, run, rise) in &mut strips {
                let (w, h) = arrange(&mut parts[range.clone()], board, !along_x);
                (*run, *rise) = if along_x { (w, h) } else { (h, w) };
            }
            strips.sort_by_key(|&(_, run, rise)| Reverse((rise, run)));
            let (mut length, mut depth) = (0, 0);
            for (range, run, rise) in strips {
                let origin = if along_x { (length, 0) } else { (0, length) };
                translate(&mut parts[range], (0, 0), origin);
                depth = depth.max(rise);
                length += run;
            }
            return if along_x {
                (length, depth)
            } else {
                (depth, length)
            };
        }
    }
    let r = offcuts::extent(parts, board);
    translate(parts, (r.x, r.y), (0, 0));
    (r.width(), r.height())
}

// Explicit row directions keep the same loads, row membership,
// individual row widths and feed length. Skip irregular loads.
fn rows(parts: &mut [Placed], sort_parts: bool, sort_rows: bool) -> bool {
    parts.sort_by_key(|p| (p.rect.y, p.rect.x));
    let mut groups = Vec::new();
    let mut top = 0;
    let mut start = 0;
    while start < parts.len() {
        let span = &parts[start..];
        if span[0].rect.y != top {
            return false;
        }
        let n = span.partition_point(|p| p.rect.y == top);
        let mut edge = 0;
        let mut depth = 0;
        for p in &span[..n] {
            if p.rect.x != edge {
                return false;
            }
            edge = p.rect.right;
            depth = depth.max(p.rect.height());
        }
        groups.push((start..start + n, edge, depth));
        top += depth;
        start += n;
    }
    if sort_rows {
        groups.sort_by_key(|&(_, w, _)| Reverse(w));
    }
    let mut y = 0;
    for (range, _, depth) in groups {
        let band = &mut parts[range];
        if sort_parts {
            band.sort_by_key(|p| Reverse(p.rect.height()));
        }
        let mut x = 0;
        for p in band {
            let (w, h) = (p.rect.width(), p.rect.height());
            p.rect = Rect {
                x,
                y,
                right: x + w,
                bottom: y + h,
            };
            x += w;
        }
        y += depth;
    }
    true
}

pub(super) fn polish(p: &Problem, old: &Layout, compact: bool) -> Option<Layout> {
    let fixed = matches!(p.goal, Goal::Feed { explicit: true });
    let mut trial = old.clone();
    offcuts::select(p, old, |_, compare| {
        if fixed {
            for (sort_parts, sort_rows) in [(false, true), (true, true), (true, false)] {
                trial.placed.clone_from(&old.placed);
                if !rows(&mut trial.placed, sort_parts, sort_rows) {
                    break;
                }
                compare(&trial);
            }
        } else {
            for axis in [false, true] {
                trial.placed.clone_from(&old.placed);
                arrange(&mut trial.placed, p.board, axis);
                compare(&trial);
                if compact && trial.compact_sheet(p) {
                    compare(&trial);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(id: usize, x: u32, y: u32, w: u32, h: u32) -> Placed {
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
    fn reorder_whole_bands_and_their_members_without_mixing_them() {
        let mut original = [
            at(0, 0, 0, 20, 30),
            at(1, 20, 0, 40, 40),
            at(2, 0, 40, 80, 10),
        ];
        let mut broken = original;
        broken[1].rect.x += 1;
        assert!(!rows(&mut broken, true, true));
        let mut broken = original;
        broken[2].rect.y += 1;
        assert!(!rows(&mut broken, true, true));
        assert!(rows(&mut original, true, true));
        original.sort_by_key(|p| p.id);
        let at = original.map(|p| (p.rect.x, p.rect.y));
        assert_eq!(at, [(40, 10), (0, 10), (0, 0)]);
    }
    #[test]
    fn a_non_slicing_subgroup_keeps_its_internal_geometry() {
        let board = Board {
            w: 100,
            h: 100,
            gap: 0,
        };
        let mut parts = [
            at(0, 10, 5, 30, 20),
            at(1, 40, 5, 20, 30),
            at(2, 10, 25, 20, 30),
            at(3, 30, 35, 30, 20),
            at(4, 60, 0, 40, 80),
        ];
        assert_eq!(arrange(&mut parts, board, true), (90, 80));
        parts.sort_by_key(|p| p.id);
        let origins = parts.map(|p| (p.rect.x, p.rect.y));
        assert_eq!(origins, [(40, 0), (70, 0), (40, 20), (60, 30), (0, 0)]);
    }
}
