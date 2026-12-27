//! Connected offcuts on a regular grid. Only store the cell boundaries
//! where an occupancy changes. Merging adjacent, identically occupied
//! rows and columns preserves four-neighbor connectivity and cell counts.

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Regions {
    pub count: u32,
    pub largest: u64,
    pub total: u64,
    pub interior: u64,
}

/// Box endpoints are in cells, with an exclusive right and bottom edge.
/// Count only free components at or above the requested area in cells.
pub(crate) fn regions(
    width: usize,
    height: usize,
    boxes: impl Iterator<Item = (usize, usize, usize, usize)>,
    threshold: u64,
) -> Regions {
    let mut stats = Regions::default();
    if width == 0 || height == 0 {
        return stats;
    }
    let n = boxes.size_hint().0.min(1024);
    let mut occupied = Vec::with_capacity(n);
    for (x, y, right, bottom) in boxes {
        let right = right.min(width);
        let bottom = bottom.min(height);
        if x < right && y < bottom {
            occupied.push((x, y, right, bottom));
        }
    }
    if occupied.len() <= 32 {
        if let Some(result) = isolated(width, height, &occupied, threshold) {
            return result;
        }
    }
    let mut xs = Vec::with_capacity(2 * occupied.len() + 2);
    let mut ys = Vec::with_capacity(2 * occupied.len() + 2);
    xs.extend([0, width]);
    ys.extend([0, height]);
    for &(x, y, right, bottom) in &occupied {
        xs.extend([x, right]);
        ys.extend([y, bottom]);
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let nx = xs.len() - 1;
    let ny = ys.len() - 1;
    let mut free = vec![true; nx * ny];
    for (x, y, r, b) in occupied {
        let x = xs.partition_point(|&v| v < x);
        let r = xs.partition_point(|&v| v < r);
        let y = ys.partition_point(|&v| v < y);
        let b = ys.partition_point(|&v| v < b);
        for j in y..b {
            free[j * nx + x..j * nx + r].fill(false);
        }
    }
    let mut stack = Vec::new();
    for seed in 0..free.len() {
        if !free[seed] {
            continue;
        }
        free[seed] = false;
        stack.push(seed);
        let mut size = 0u64;
        let mut exterior = false;
        while let Some(k) = stack.pop() {
            let (i, j) = (k % nx, k / nx);
            exterior |= i == 0 || i + 1 == nx || j == 0 || j + 1 == ny;
            let area = ((xs[i + 1] - xs[i]) as u64).saturating_mul((ys[j + 1] - ys[j]) as u64);
            size = size.saturating_add(area);
            let mut visit = |p: usize| {
                if std::mem::take(&mut free[p]) {
                    stack.push(p);
                }
            };
            if i > 0 {
                visit(k - 1)
            }
            if i + 1 < nx {
                visit(k + 1)
            }
            if j > 0 {
                visit(k - nx)
            }
            if j + 1 < ny {
                visit(k + nx)
            }
        }
        if size >= threshold {
            stats.count += 1;
            if !exterior {
                stats.interior = stats.interior.saturating_add(size);
            }
            stats.total = stats.total.saturating_add(size);
            stats.largest = stats.largest.max(size);
        }
    }
    stats
}

// When every box is separated even at the corners and no box
// connects opposite edges, the free cells form one exterior region.
// Any path crossing a box can be rerouted along its one-cell rim.
// This rim is connected inside the sheet and cannot hit another box.
fn isolated(
    width: usize,
    height: usize,
    boxes: &[(usize, usize, usize, usize)],
    threshold: u64,
) -> Option<Regions> {
    let mut free = width.checked_mul(height)?;
    for (i, &(x, y, r, b)) in boxes.iter().enumerate() {
        if x == 0 && r == width
            || y == 0 && b == height
            || boxes[..i]
                .iter()
                .any(|&(u, v, a, c)| u <= r && a >= x && v <= b && c >= y)
        {
            return None;
        }
        free -= (r - x) * (b - y);
    }
    let total = free as u64;
    Some(if total >= threshold {
        Regions {
            count: 1,
            total,
            largest: total,
            interior: 0,
        }
    } else {
        Regions::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_boxes_need_a_free_path_along_the_rim() {
        let separate = [(0, 0, 3, 5), (4, 6, 8, 8), (9, 1, 10, 4)];
        let open = Regions {
            count: 1,
            largest: 54,
            total: 54,
            interior: 0,
        };
        assert_eq!(isolated(10, 8, &separate, 54), Some(open));
        assert_eq!(isolated(10, 8, &separate, 55), Some(Regions::default()));

        for wall in [&[(0, 0, 3, 5), (3, 5, 10, 8)][..], &[(2, 0, 3, 8)][..]] {
            assert!(isolated(10, 8, wall, 1).is_none());
            assert_eq!(regions(10, 8, wall.iter().copied(), 1).count, 2);
        }
    }

    #[test]
    fn compressed_grid_preserves_cell_area_and_separates_diagonal_contact() {
        let crossings = [(0, 0, 20, 7), (20, 7, 33, 19)];
        // Top-right 13*7, bottom-left 20*12.
        assert_eq!(
            regions(33, 19, crossings.into_iter(), 1),
            Regions {
                interior: 0,
                count: 2,
                total: 331,
                largest: 240
            }
        );
        assert_eq!(
            regions(33, 19, crossings.into_iter(), 92),
            Regions {
                interior: 0,
                count: 1,
                total: 240,
                largest: 240
            }
        );
        let extremes = [(0, 0, 1, 1), (5000, 0, 10_000, 20_000)];
        assert_eq!(
            regions(10_000, 10_000, extremes.into_iter(), 50),
            Regions {
                interior: 0,
                count: 1,
                total: 49_999_999,
                largest: 49_999_999
            }
        );
    }

    #[test]
    fn interior_pockets_do_not_include_free_cells_touching_the_border() {
        let ring = [
            (5, 5, 25, 10),
            (5, 20, 25, 25),
            (5, 10, 10, 20),
            (20, 10, 25, 20),
        ];
        assert_eq!(
            regions(30, 30, ring.into_iter(), 50),
            Regions {
                count: 2,
                total: 600,
                largest: 500,
                interior: 100,
            }
        );
        assert_eq!(regions(30, 30, ring.into_iter(), 101).interior, 0);
    }

    #[test]
    fn compressed_components_match_a_cell_by_cell_flood_fill() {
        let mut seed = 7523u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as usize >> 8) % n
        };
        for _ in 0..250 {
            let (w, h) = (next(43), next(35));
            // Include overlapping, zero-size and clipped kerf footprints.
            let boxes = (0..next(21))
                .map(|_| {
                    let (x, y) = (next(w + 4), next(h + 4));
                    (x, y, x + next(17), y + next(14))
                })
                .collect::<Vec<_>>();
            let mut cells = vec![true; w * h];
            for &(x, y, right, bottom) in &boxes {
                for j in y..bottom.min(h) {
                    for i in x..right.min(w) {
                        cells[j * w + i] = false;
                    }
                }
            }
            let mut components = Vec::new();
            for seed in 0..cells.len() {
                if !cells[seed] {
                    continue;
                }
                let mut queue = vec![(seed % w, seed / w)];
                let (mut size, mut exterior) = (0u64, false);
                while let Some((x, y)) = queue.pop() {
                    if x >= w || y >= h || !std::mem::take(&mut cells[y * w + x]) {
                        continue;
                    }
                    size += 1;
                    exterior |= x == 0 || x + 1 == w || y == 0 || y + 1 == h;
                    queue.extend([
                        (x.wrapping_sub(1), y),
                        (x + 1, y),
                        (x, y.wrapping_sub(1)),
                        (x, y + 1),
                    ]);
                }
                components.push((size, exterior));
            }
            for threshold in [1, 50] {
                let mut exact = Regions::default();
                for &(size, exterior) in &components {
                    if size < threshold {
                        continue;
                    }
                    exact.count += 1;
                    exact.total += size;
                    exact.largest = exact.largest.max(size);
                    if !exterior {
                        exact.interior += size;
                    }
                }
                assert_eq!(
                    regions(w, h, boxes.iter().copied(), threshold),
                    exact,
                    "{w}x{h} {boxes:?}"
                );
            }
        }
    }
}
