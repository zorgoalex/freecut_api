//! Physical validation independent of the integer layout constructors.
use super::{Placement, Solution, EPS};

/// A zero Euclidean distance can mean either legal edge contact or a
/// positive-area overlap. Check the latter independently, even at zero kerf.
pub(crate) fn separated(a: &Placement, b: &Placement, gap: f64) -> bool {
    let dx = (a.x_mm - b.x_mm - b.width_mm).max(b.x_mm - a.x_mm - a.width_mm);
    let dy = (a.y_mm - b.y_mm - b.height_mm).max(b.y_mm - a.y_mm - a.height_mm);
    if dx < -EPS && dy < -EPS {
        return false;
    }
    let required = (gap - EPS).max(0.0);
    dx.max(0.0).powi(2) + dy.max(0.0).powi(2) >= required * required
}

pub(crate) fn valid_load(placements: &[Placement], width: f64, height: f64, gap: f64) -> bool {
    placements.iter().enumerate().all(|(i, a)| {
        a.x_mm >= -EPS
            && a.y_mm >= -EPS
            && a.width_mm > 0.0
            && a.height_mm > 0.0
            && a.x_mm + a.width_mm <= width + EPS
            && a.y_mm + a.height_mm <= height + EPS
            && placements[i + 1..].iter().all(|b| separated(a, b, gap))
    })
}

pub(crate) fn valid_sheet(s: &Solution, gap: f64, slicing: bool) -> bool {
    let trim = s.trim_mm;
    let width = s.width_mm - trim.left - trim.right;
    let height = s.height_mm - trim.top - trim.bottom;
    !s.placements.is_empty()
        && valid_load(&s.placements, width, height, gap)
        && (!slicing || sliceable(&s.placements, gap))
}

/// A full cut along either axis is safe: restricting an existing cut
/// tree to either group prunes its empty branches. Split close to the
/// median when possible and recurse only on the smaller side.
pub(super) fn through_cuts<T, C: Copy + PartialOrd>(
    mut parts: &mut [T],
    bounds: &impl Fn(&T, bool) -> (C, C),
) -> bool {
    while parts.len() > 1 {
        let mut cut = None;
        for horizontal in [false, true] {
            parts.sort_unstable_by(|a, b| {
                bounds(a, horizontal)
                    .0
                    .partial_cmp(&bounds(b, horizontal).0)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut end = bounds(&parts[0], horizontal).1;
            for (i, p) in parts.iter().enumerate().skip(1) {
                let (start, stop) = bounds(p, horizontal);
                if end <= start {
                    cut = Some(i);
                    if i >= parts.len() / 2 {
                        break;
                    }
                }
                if stop > end {
                    end = stop;
                }
            }
            if cut.is_some() {
                break;
            }
        }
        let Some(i) = cut else {
            return false;
        };
        let (a, b) = parts.split_at_mut(i);
        let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
        if !through_cuts(small, bounds) {
            return false;
        }
        parts = large;
    }
    true
}

pub(crate) fn sliceable(placements: &[Placement], gap: f64) -> bool {
    let mut parts: Vec<_> = placements.iter().collect();
    through_cuts(&mut parts, &|p, horizontal| {
        if horizontal {
            (p.y_mm + EPS, p.y_mm + p.height_mm + gap)
        } else {
            (p.x_mm + EPS, p.x_mm + p.width_mm + gap)
        }
    })
}

pub(crate) fn stock_sliceable(stock: &cut_optimizer_2d::ResultStockPiece, gap: usize) -> bool {
    let mut parts: Vec<_> = stock.cut_pieces.iter().collect();
    through_cuts(&mut parts, &|p, horizontal| {
        if horizontal {
            (p.y, p.y.saturating_add(p.length).saturating_add(gap))
        } else {
            (p.x, p.x.saturating_add(p.width).saturating_add(gap))
        }
    })
}
