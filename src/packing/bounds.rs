//! Additional lower bounds for the padded constructions. Each map
//! preserves every possible 1D sum of lengths within the original
//! extent. In 2D, every precedence chain on each axis therefore still
//! fits, so the two axes may be rescaled independently. No rounded
//! ratio is ever used to rule out a placement.

use super::{area, Board, Part};

// A dual feasible function for each axis. A length x uses
// ceil((k+1)*x / extent)-1 slots. Non-overlapping intervals together use
// strictly fewer than k+1 slots, hence at most k. Integrate the slot count
// across the other axis. Taking the cheaper legal orientation for every
// part keeps this a lower bound, even for mixed rotation constraints.
// Only the padded constructions below use this bound.
pub(super) fn sheet_bound(parts: &[Part], board: Board, stop: usize) -> usize {
    let mut lower = parts
        .iter()
        .map(|p| area(p.w, p.h))
        .sum::<u64>()
        .div_ceil(area(board.w, board.h)) as usize;
    for (width, height, turn) in [(board.w, board.h, false), (board.h, board.w, true)] {
        for k in 1..=7 {
            if lower >= stop {
                return lower;
            }
            let cost = |w: u32, h: u32| {
                let slots = ((k + 1) * w - 1) / width;
                area(slots, h)
            };
            let mut used = 0;
            for p in parts {
                let (w, h) = if turn { (p.h, p.w) } else { (p.w, p.h) };
                let alt = p.rotate && h <= width && w <= height;
                used += if !alt {
                    cost(w, h)
                } else if w > width || h > height {
                    cost(h, w)
                } else {
                    cost(w, h).min(cost(h, w))
                };
            }
            lower = lower.max(used.div_ceil(area(k, height)) as usize);
        }
    }
    combined_bound(parts, board, stop, lower)
}

struct Projection {
    span: u32,
    // Side length of each part along this axis, unturned and turned.
    weights: Vec<(u32, u32)>,
    limits: [u32; 3],
}

impl Projection {
    fn dominates(&self, other: &Self) -> bool {
        // A stronger projection charges at least as much for each piece
        // and allows at most as much at each shorter film length.
        self.limits
            .iter()
            .zip(other.limits)
            .all(|(&x, y)| area(x, other.span) <= area(y, self.span))
            && self
                .weights
                .iter()
                .zip(&other.weights)
                .all(|(&(a, b), &(c, d))| {
                    area(a, other.span) >= area(c, self.span)
                        && area(b, other.span) >= area(d, self.span)
                })
    }
}

fn transforms(
    parts: &[Part],
    extent: u32,
    turn: bool,
    limits: Option<[u32; 3]>,
) -> Vec<Projection> {
    let mut list = Vec::<Projection>::new();
    let mut add = |map: &dyn Fn(u32) -> u32| {
        let span = map(extent);
        let weights = parts
            .iter()
            .map(|p| {
                let (w, h) = if turn { (p.h, p.w) } else { (p.w, p.h) };
                let a = map(w.min(extent));
                let b = if p.rotate { map(h.min(extent)) } else { a };
                (a, b)
            })
            .collect();
        let limits = limits.map_or([span; 3], |cuts| {
            cuts.map(|x| if x == 0 { 0 } else { map(x) })
        });
        let new = Projection {
            span,
            weights,
            limits,
        };
        if list.iter().any(|q| q.dominates(&new)) {
            return;
        }
        list.retain(|q| !new.dominates(q));
        list.push(new);
    };
    add(&|x| x);
    for k in 1..=7 {
        add(&|x| ((k + 1) * x - 1) / extent);
    }
    let mut breaks = parts
        .iter()
        .flat_map(|p| [p.w, p.h])
        .chain(limits.into_iter().flatten())
        .filter(|&x| x > 0 && x <= extent)
        .map(|x| x.min(extent - x + 1))
        .filter(|&k| k <= extent / 2)
        .collect::<Vec<_>>();
    breaks.sort_unstable();
    breaks.dedup();
    for k in breaks {
        // Carlier, Clautiaux & Moukrim (2007), f0 and f2.
        // A part longer than extent-k cannot share a line with
        // any part of length at least k.
        add(&|x| {
            if x < k {
                0
            } else if x > extent - k {
                extent
            } else {
                x
            }
        });
        // Count complete k-blocks, charging a long part for
        // the number of blocks made unavailable by it.
        add(&|x| match (2 * x).cmp(&extent) {
            std::cmp::Ordering::Greater => 2 * (extent / k - (extent - x) / k),
            std::cmp::Ordering::Equal => extent / k,
            std::cmp::Ordering::Less => 2 * (x / k),
        });
    }
    list
}

fn combined_bound(parts: &[Part], board: Board, stop: usize, mut lower: usize) -> usize {
    // Limit both the number of candidate breakpoints and the maximum
    // sum of transformed areas (64 * (2 * 10^8)^2 fits u64).
    if lower >= stop || parts.len() > 64 {
        return lower;
    }
    let x = transforms(parts, board.w, false, None);
    let y = transforms(parts, board.h, true, None);
    for a in &x {
        for b in &y {
            let used = projected_area(parts, board, a, b);
            lower = lower.max(used.div_ceil(area(a.span, b.span)) as usize);
            if lower >= stop {
                return lower;
            }
        }
    }
    lower
}

fn projected_area(parts: &[Part], board: Board, a: &Projection, b: &Projection) -> u64 {
    let mut used = 0;
    for (p, (&(w, wr), &(h, hr))) in parts.iter().zip(a.weights.iter().zip(&b.weights)) {
        let turned = p.rotate && p.h <= board.w && p.w <= board.h;
        used += if !turned {
            area(w, h)
        } else if p.w > board.w || p.h > board.h {
            area(wr, hr)
        } else {
            area(w, h).min(area(wr, hr))
        };
    }
    used
}

/// Reject a proposed combination of stopping lengths only if even the
/// cheapest legal orientation of every part exceeds its total capacity.
/// Each map above is nondecreasing and superadditive on [0, extent].
/// Therefore a chain fitting length L also fits the mapped length f(L),
/// including on loads that stop at a mark before the end of the sheet.
pub(super) fn filter_lengths(
    parts: &[Part],
    board: Board,
    along_x: bool,
    lengths: [u32; 3],
    options: &mut Vec<[usize; 3]>,
) {
    if parts.len() > 64 || options.is_empty() {
        return;
    }
    let x = transforms(parts, board.w, false, along_x.then_some(lengths));
    let y = transforms(parts, board.h, true, (!along_x).then_some(lengths));
    for a in &x {
        for b in &y {
            let needed = projected_area(parts, board, a, b);
            options.retain(|bins| {
                let capacity = (0..3)
                    .map(|i| bins[i] as u64 * area(a.limits[i], b.limits[i]))
                    .sum::<u64>();
                capacity >= needed
            });
            if options.is_empty() {
                return;
            }
        }
    }
}

const LIFT_LIMIT: usize = 32;
const WORDS: usize = 64;
const GRID: u32 = (WORDS * u64::BITS as usize - 1) as u32;

// Every precedence chain uses at most one dimension of each part.
// Start with all reachable chain lengths on the axis. Rounding each
// length and capacity down in the same units preserves every fit.
// The largest reachable length is itself a valid reduced capacity.
//
// Raise one part at a time. If its weight is x, its companions in any
// feasible chain sum to at most floor(full - x). Increase x up to the
// remaining space. Keep the old bits AND extend them with the raised
// alternatives. This permits some duplicate parts in the relaxed set,
// but every feasible chain is still represented at the next step.
fn lifted_axis(parts: &[Part], board: Board, along_y: bool) -> ([(u32, u32); LIFT_LIMIT], u32) {
    let extent = if along_y { board.h } else { board.w };
    let mut step = extent;
    // Prefer exact units when all sizes share a coarse grid.
    let unit = extent.div_ceil(GRID);
    'parts: for p in parts {
        for mut dim in [p.w, p.h] {
            while dim != 0 {
                (step, dim) = (dim, step % dim);
            }
            if step <= unit {
                break 'parts;
            }
        }
    }
    let unit = step.max(unit);
    let mut weights = [(0, 0); LIFT_LIMIT];
    let span = extent / unit;
    let mut bits = [0_u64; WORDS];
    bits[0] = 1;
    let acc = &mut bits[..=span as usize / 64];
    // Descend so a single step never adds both orientations.
    fn extend(bits: &mut [u64], a: u32, b: u32) {
        let n = bits.len();
        let x = (a / 64) as usize;
        let y = (b / 64) as usize;
        for i in (0..n - x.min(y)).rev() {
            let v = bits[i];
            if v == 0 {
                continue;
            }
            if i + x < n {
                bits[i + x] |= v << (a & 63);
                if i + x + 1 < n && a & 63 != 0 {
                    bits[i + x + 1] |= v >> (64 - (a & 63));
                }
            }
            if a != b && i + y < n {
                bits[i + y] |= v << (b & 63);
                if i + y + 1 < n && b & 63 != 0 {
                    bits[i + y + 1] |= v >> (64 - (b & 63));
                }
            }
        }
    }
    // Bit zero is always set, including when a side rounds to zero.
    fn floor(bits: &[u64], value: u32) -> u32 {
        let mut i = (value / 64) as usize;
        let mut word = bits[i] & (u64::MAX >> (63 - (value & 63)));
        while word == 0 {
            i -= 1;
            word = bits[i];
        }
        i as u32 * 64 + 63 - word.leading_zeros()
    }
    for (p, w) in parts.iter().zip(&mut weights) {
        let (x, y) = if along_y { (p.h, p.w) } else { (p.w, p.h) };
        let normal = p.w <= board.w && p.h <= board.h;
        let turned = p.rotate && p.h <= board.w && p.w <= board.h;
        let a = (if normal { x } else { y }) / unit;
        let b = (if turned { y } else { x }) / unit;
        *w = (a, b);
        extend(acc, a, b);
    }
    let full = floor(acc, span);
    for w in &mut weights[..parts.len()] {
        let (x, y) = *w;
        let a = full - floor(acc, full - x);
        let b = full - floor(acc, full - y);
        if a > x || b > y {
            *w = (a, b);
            extend(acc, a, b);
        }
    }
    (weights, full)
}

// Only prune attempts to use fewer padded sheets. The incumbent
// may still need a valid cut tree, offcut polishing or a separate
// placement with diagonal clearance.
pub(super) fn cannot_reduce(parts: &[Part], board: Board, target: usize) -> bool {
    if !(6..=LIFT_LIMIT).contains(&parts.len()) || !(1..=4).contains(&target) {
        return false;
    }
    let cap = area(board.w, board.h) * target as u64;
    let total = parts.iter().map(|p| area(p.w, p.h)).sum::<u64>();
    if total < cap - cap / 16
        || parts.iter().any(|p| {
            !(p.w <= board.w && p.h <= board.h || p.rotate && p.h <= board.w && p.w <= board.h)
        })
    {
        return false;
    }
    let (a, w) = lifted_axis(parts, board, false);
    let (b, h) = lifted_axis(parts, board, true);
    // Each orientation uses a pair of transformed sides. The sum of
    // the cheaper areas cannot exceed the transformed stock capacity.
    let needed = a
        .iter()
        .zip(b)
        .take(parts.len())
        .map(|(&(x, r), (y, s))| area(x, y).min(area(r, s)))
        .sum::<u64>();
    needed > area(w, h) * target as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projections_also_preserve_sums_on_partial_loads() {
        for extent in 2..=36 {
            let parts = (1..=extent)
                .map(|w| Part {
                    w,
                    h: 1,
                    rotate: false,
                })
                .collect::<Vec<_>>();
            for projection in transforms(&parts, extent, false, Some([0, extent / 2, extent])) {
                let f = |i: u32| {
                    if i == 0 {
                        0
                    } else {
                        projection.weights[i as usize - 1].0
                    }
                };
                assert_eq!(projection.limits, [0, f(extent / 2), projection.span]);
                for a in 0..=extent {
                    for b in 0..=extent - a {
                        assert!(f(a) + f(b) <= f(a + b));
                    }
                }
            }
        }
    }

    #[test]
    fn raised_lengths_preserve_every_feasible_chain_with_and_without_rotation() {
        // Enumerate all axis projections of up to eight pieces, including
        // every subset. Test both sides of word boundaries and cases
        // where scaling is exact, truncated or maps a short side to zero.
        let mut seed = 907_u32;
        let mut roll = |max| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            1 + (seed >> 5) % max
        };
        for size in [63, 64, 65, 129, 4095, 4096, 4097, 8207, 100_000_000] {
            for factor in [1, 1000] {
                if size > 100_000_000 / factor {
                    continue;
                }
                let board = Board {
                    w: size * factor,
                    h: (size - size / 5) * factor,
                    gap: 0,
                };
                for _ in 0..28 {
                    let mut parts = Vec::new();
                    for i in 0..8 {
                        let w = roll(size) * factor;
                        let h = roll(board.h / factor) * factor;
                        let (w, h) = match i {
                            0 => (factor, factor),
                            1 => (board.h, board.w), // must turn
                            2 => (roll(63) * factor, board.h / 2),
                            _ => (w, h),
                        };
                        parts.push(Part {
                            w,
                            h,
                            rotate: i % 3 != 0,
                        });
                    }
                    for along_y in [false, true] {
                        let (weights, cap) = lifted_axis(&parts, board, along_y);
                        assert!(cap <= 4095);
                        let limit = if along_y { board.h } else { board.w };
                        let mut subsets = vec![(0, 0)];
                        for (p, (x, y)) in parts.iter().zip(weights) {
                            let n = subsets.len();
                            for (w, h, c, allowed) in [(p.w, p.h, x, true), (p.h, p.w, y, p.rotate)]
                            {
                                if !allowed || w > board.w || h > board.h {
                                    continue;
                                }
                                let side = if along_y { h } else { w };
                                for k in 0..n {
                                    let (a, b) = subsets[k];
                                    if a + side <= limit {
                                        assert!(
                                            b + c <= cap,
                                            "axis {limit}, side {side}, {b} + {c} > {cap}"
                                        );
                                        subsets.push((a + side, b + c));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn complementary_lengths_can_rule_out_a_nearly_full_sheet() {
        let board = Board {
            w: 20,
            h: 20,
            gap: 0,
        };
        let parts =
            [(5, 10), (12, 9), (9, 7), (5, 5), (11, 5), (6, 11), (5, 5)].map(|(w, h)| Part {
                w,
                h,
                rotate: false,
            });
        // 392 / 400. A 12-wide part leaves room for at most 6 on
        // the same horizontal line. The complementary height for 7
        // is at most 12. The resulting area is 419 > 400.
        assert!(cannot_reduce(&parts, board, 1));
        let exact = [Part {
            w: 10,
            h: 5,
            rotate: true,
        }; 8];
        assert!(!cannot_reduce(&exact, board, 1));
        assert!(!cannot_reduce(&[exact[0]; 33], board, 1));
        assert!(!cannot_reduce(&parts, board, 0));
    }
}
