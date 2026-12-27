/// Implementation of the Maximal Rectangles Algorithms for bin packing.
/// [A Thousand Ways to Pack the Bin](http://pds25.egloos.com/pds/201504/21/98/RectangleBinPack.pdf)
use super::*;
use crate::guillotine::RotateCutPieceHeuristic;

use rand::distributions::{Distribution, Standard};
use rand::prelude::*;
use smallvec::{smallvec, SmallVec};

use std::borrow::Borrow;
use std::cmp;

/// Heuristics for deciding which of the free rectangles to place the demand piece in.
#[derive(Copy, Clone)]
pub(crate) enum FreeRectChoiceHeuristic {
    BestShortSideFit,
    BestLongSideFit,
    BestAreaFit,
    BottomLeftRule,
    ContactPointRule,
}

impl Distribution<FreeRectChoiceHeuristic> for Standard {
    fn sample<R: Rng + ?Sized>(&self, rng: &mut R) -> FreeRectChoiceHeuristic {
        match rng.gen_range(0..5) {
            0 => FreeRectChoiceHeuristic::BestShortSideFit,
            1 => FreeRectChoiceHeuristic::BestLongSideFit,
            2 => FreeRectChoiceHeuristic::BestAreaFit,
            3 => FreeRectChoiceHeuristic::BottomLeftRule,
            _ => FreeRectChoiceHeuristic::ContactPointRule,
        }
    }
}

// A contact score only depends on the intervals on four opposing
// edges. Keep this index out of small bins and all positive-kerf jobs.
#[derive(Debug, Default)]
struct Contacts(Option<Box<Edges>>);

// Genetic offspring change membership. Prefer rebuilding from the
// surviving pieces on first use to cloning four edges per piece.
impl Clone for Contacts {
    fn clone(&self) -> Self {
        Self::default()
    }
}

type Intervals = SmallVec<[(usize, usize); 2]>;

#[derive(Debug, Default)]
struct Edges {
    left: std::collections::HashMap<usize, Intervals>,
    right: std::collections::HashMap<usize, Intervals>,
    top: std::collections::HashMap<usize, Intervals>,
    bottom: std::collections::HashMap<usize, Intervals>,
}

impl Edges {
    fn add(&mut self, r: Rect) {
        let span = (r.y, r.y + r.length);
        self.left.entry(r.x).or_default().push(span);
        self.right.entry(r.x + r.width).or_default().push(span);
        let span = (r.x, r.x + r.width);
        self.top.entry(r.y).or_default().push(span);
        self.bottom.entry(r.y + r.length).or_default().push(span);
    }

    fn score(&self, x: usize, y: usize, right: usize, bottom: usize) -> usize {
        let overlap = |row: Option<&Intervals>, start, end| -> usize {
            row.into_iter()
                .flatten()
                .map(|&(a, b)| common_interval_length(a, b, start, end))
                .sum()
        };
        overlap(self.right.get(&x), y, bottom)
            + overlap(self.left.get(&right), y, bottom)
            + overlap(self.bottom.get(&y), x, right)
            + overlap(self.top.get(&bottom), x, right)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct MaxRectsBin {
    width: usize,
    length: usize,
    blade_width: usize,
    pattern_direction: PatternDirection,
    cut_pieces: SmallVec<[UsedCutPiece; 8]>,
    free_rects: SmallVec<[Rect; 8]>,
    price: usize,
    contacts: Contacts,
}

impl Bin for MaxRectsBin {
    type Heuristic = (FreeRectChoiceHeuristic, RotateCutPieceHeuristic);

    fn new(
        width: usize,
        length: usize,
        blade_width: usize,
        pattern_direction: PatternDirection,
        price: usize,
    ) -> Self {
        // We start with a single big free rectangle that spans the whole bin.
        let free_rect = Rect {
            x: 0,
            y: 0,
            width,
            length,
        };

        let free_rects = smallvec![free_rect];

        MaxRectsBin {
            width,
            length,
            free_rects,
            blade_width,
            pattern_direction,
            contacts: Contacts::default(),
            cut_pieces: Default::default(),
            price,
        }
    }

    fn fitness(&self) -> f64 {
        // We don't want cut loss from the blade width to penalize the fitness
        // so we calculate the used area including the cut loss.
        let half_blade_width = self.blade_width as f64 / 2.0;
        let used_area = self.cut_pieces.iter().fold(0.0, |acc, p| {
            let rect = &p.rect;
            let width: f64 = rect.width as f64
                + f64::min(rect.x as f64, half_blade_width)
                + f64::min(
                    self.width as f64 - rect.width as f64 - rect.x as f64,
                    half_blade_width,
                );

            let length: f64 = rect.length as f64
                + f64::min(rect.y as f64, half_blade_width)
                + f64::min(
                    self.length as f64 - rect.length as f64 - rect.y as f64,
                    half_blade_width,
                );

            acc + width * length
        });

        let total_area = self.width as f64 * self.length as f64;
        if total_area == 0.0 {
            return 0.0;
        }
        let util = used_area / total_area;

        // V15: zones-aware fitness (same as guillotine).
        let (n_zones, largest_zone_area) =
            free_rect_connected_components(&self.free_rects, self.blade_width);
        let lambda_z = ga_zone_penalty();
        let lambda_f = ga_fill_penalty();

        let zone_factor = (-(lambda_z * (n_zones.saturating_sub(1)) as f64)).exp();

        let total_free: f64 = self
            .free_rects
            .iter()
            .fold(0, |acc, fr| acc + fr.width as u64 * fr.length as u64) as f64;
        let largest_fill = if total_free > 0.0 {
            largest_zone_area as f64 / total_free
        } else {
            1.0
        };
        let fill_factor = (-(lambda_f * (1.0 - largest_fill))).exp();

        util.powf(2.0) * zone_factor * fill_factor
    }

    fn used_area(&self) -> u64 {
        self.cut_pieces.iter().fold(0u64, |acc, p| {
            acc + p.rect.width as u64 * p.rect.length as u64
        })
    }

    fn price(&self) -> usize {
        self.price
    }

    fn remove_cut_pieces<I>(&mut self, cut_pieces: I) -> usize
    where
        I: Iterator,
        I::Item: Borrow<UsedCutPiece>,
    {
        let old_len = self.cut_pieces.len();
        for cut_piece_to_remove in cut_pieces {
            for i in (0..self.cut_pieces.len()).rev() {
                if &self.cut_pieces[i] == cut_piece_to_remove.borrow() {
                    self.contacts.0 = None;
                    let removed_piece = self.cut_pieces.remove(i);
                    self.free_rects.push(removed_piece.rect);
                }
            }
        }
        old_len - self.cut_pieces.len()
    }

    fn cut_pieces(&self) -> std::slice::Iter<'_, UsedCutPiece> {
        self.cut_pieces.iter()
    }

    fn possible_heuristics() -> Vec<Self::Heuristic> {
        vec![
            (
                FreeRectChoiceHeuristic::BestShortSideFit,
                RotateCutPieceHeuristic::PreferUpright,
            ),
            (
                FreeRectChoiceHeuristic::BestLongSideFit,
                RotateCutPieceHeuristic::PreferUpright,
            ),
            (
                FreeRectChoiceHeuristic::BestAreaFit,
                RotateCutPieceHeuristic::PreferUpright,
            ),
            (
                FreeRectChoiceHeuristic::BottomLeftRule,
                RotateCutPieceHeuristic::PreferUpright,
            ),
            (
                FreeRectChoiceHeuristic::ContactPointRule,
                RotateCutPieceHeuristic::PreferUpright,
            ),
            (
                FreeRectChoiceHeuristic::BestShortSideFit,
                RotateCutPieceHeuristic::PreferRotated,
            ),
            (
                FreeRectChoiceHeuristic::BestLongSideFit,
                RotateCutPieceHeuristic::PreferRotated,
            ),
            (
                FreeRectChoiceHeuristic::BestAreaFit,
                RotateCutPieceHeuristic::PreferRotated,
            ),
            (
                FreeRectChoiceHeuristic::BottomLeftRule,
                RotateCutPieceHeuristic::PreferRotated,
            ),
            (
                FreeRectChoiceHeuristic::ContactPointRule,
                RotateCutPieceHeuristic::PreferRotated,
            ),
        ]
    }

    fn prefers_rotation(heuristic: &Self::Heuristic) -> bool {
        matches!(heuristic.1, RotateCutPieceHeuristic::PreferRotated)
    }

    fn can_improve_fitness(&self, piece: &CutPieceWithId, best: f64) -> bool {
        // With nonnegative penalties, fitness cannot exceed squared
        // utilization. Give every edge its full half-blade allowance.
        // This overestimates the credit near a stock boundary.
        let gap = self.blade_width as f64;
        let capacity = self.width as f64 * self.length as f64;
        let padded = |w: usize, h: usize| (w as f64 + gap) * (h as f64 + gap);
        let occupied = self
            .cut_pieces
            .iter()
            .fold(0., |sum, p| sum + padded(p.rect.width, p.rect.length));
        // The clipped half-blade allowances below can yield quarters
        // of a square unit. Only prune within exact f64 quarter units,
        // including the candidate. Otherwise evaluate the full insertion.
        let upper_area = occupied + padded(piece.width, piece.length);
        if capacity >= (1u64 << 53) as f64 || upper_area >= (1u64 << 51) as f64 {
            return true;
        }
        let util = upper_area / capacity;
        if util.powf(2.0) > best {
            return true;
        }
        // Keep full evaluation outside exact half-integer dimensions
        // and if the sum of free areas might overflow. Each old space
        // can produce at most four fragments on the next insertion.
        !(capacity * (self.free_rects.len() as f64) < (u64::MAX / 5) as f64
            && self.width.max(self.length).max(self.blade_width) as u64 <= (1 << 50)
            && ga_zone_penalty() >= 0.0
            && ga_fill_penalty() >= 0.0)
    }

    fn can_fit(&self, piece: &CutPieceWithId) -> bool {
        self.free_rects.iter().any(|space| {
            !space
                .fit_cut_piece(self.pattern_direction, piece, false)
                .is_none()
        })
    }

    fn placements(mut self) -> ResultStockPiece {
        self.free_rects.clear();
        self.into()
    }

    fn insert_cut_piece_with_heuristic(
        &mut self,
        cut_piece: &CutPieceWithId,
        heuristic: &Self::Heuristic,
    ) -> bool {
        self.insert_with_heuristics(cut_piece, heuristic.0, heuristic.1)
    }

    fn insert_cut_piece_random_heuristic<R>(
        &mut self,
        cut_piece: &CutPieceWithId,
        rng: &mut R,
    ) -> bool
    where
        R: Rng + ?Sized,
    {
        self.insert_cut_piece_with_heuristic(cut_piece, &rng.gen())
    }

    fn matches_stock_piece(&self, stock_piece: &StockPiece) -> bool {
        self.width == stock_piece.width
            && self.length == stock_piece.length
            && self.pattern_direction == stock_piece.pattern_direction
            && self.price == stock_piece.price
    }
}

impl MaxRectsBin {
    /// Insert demand piece in bin if it fits.
    fn insert_with_heuristics(
        &mut self,
        cut_piece: &CutPieceWithId,
        rect_choice: FreeRectChoiceHeuristic,
        rotate_preference: RotateCutPieceHeuristic,
    ) -> bool {
        let prefer_rotated = rotate_preference == RotateCutPieceHeuristic::PreferRotated;

        if matches!(rect_choice, FreeRectChoiceHeuristic::ContactPointRule)
            && self.blade_width == 0
            && self.cut_pieces.len() >= 80
            && self.free_rects.len() >= 16
            && self.contacts.0.is_none()
        {
            let mut index = Box::<Edges>::default();
            for c in &self.cut_pieces {
                index.add(c.rect);
            }
            self.contacts.0 = Some(index);
        }
        if let Some((best_rect, is_rotated)) =
            self.find_placement_for_cut_piece(cut_piece, rect_choice, prefer_rotated)
        {
            let padded = self.with_clearance(best_rect);
            self.carve(padded);
            if let Some(index) = &mut self.contacts.0 {
                index.add(best_rect);
            }

            let pattern_direction = if is_rotated {
                cut_piece.pattern_direction.rotated()
            } else {
                cut_piece.pattern_direction
            };
            self.cut_pieces.push(UsedCutPiece {
                id: cut_piece.id,
                external_id: cut_piece.external_id,
                rect: best_rect,
                can_rotate: cut_piece.can_rotate,
                pattern_direction,
                is_rotated,
            });

            true
        } else {
            false
        }
    }

    fn find_placement_for_cut_piece(
        &self,
        cut_piece: &CutPieceWithId,
        rect_choice: FreeRectChoiceHeuristic,
        prefer_rotated: bool,
    ) -> Option<(Rect, bool)> {
        match rect_choice {
            FreeRectChoiceHeuristic::BottomLeftRule => {
                self.find_placement_bottom_left(cut_piece, prefer_rotated)
            }
            FreeRectChoiceHeuristic::BestShortSideFit => {
                self.find_placement_best_short_side_fit(cut_piece, prefer_rotated)
            }
            FreeRectChoiceHeuristic::BestLongSideFit => {
                self.find_placement_best_long_side_fit(cut_piece, prefer_rotated)
            }
            FreeRectChoiceHeuristic::BestAreaFit => {
                self.find_placement_best_area_fit(cut_piece, prefer_rotated)
            }
            FreeRectChoiceHeuristic::ContactPointRule => {
                self.find_placement_contact_point(cut_piece, prefer_rotated)
            }
        }
    }

    fn find_placement_bottom_left(
        &self,
        cut_piece: &CutPieceWithId,
        prefer_rotated: bool,
    ) -> Option<(Rect, bool)> {
        let mut best_rect = Rect::default();
        let mut best_y = std::usize::MAX;
        let mut best_x = std::usize::MAX;
        let mut best_fit = Fit::None;

        for free_rect in &self.free_rects {
            let fit = free_rect.fit_cut_piece(self.pattern_direction, cut_piece, prefer_rotated);
            if fit.is_upright() {
                let top_side_y = free_rect.y + cut_piece.length;
                if top_side_y < best_y || (top_side_y == best_y && free_rect.x < best_x) {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.width;
                    best_rect.length = cut_piece.length;
                    best_y = top_side_y;
                    best_x = free_rect.x;
                    best_fit = fit;
                }
            } else if fit.is_rotated() {
                let top_side_y = free_rect.y + cut_piece.width;
                if top_side_y < best_y || (top_side_y == best_y && free_rect.x < best_x) {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.length;
                    best_rect.length = cut_piece.width;
                    best_y = top_side_y;
                    best_x = free_rect.x;
                    best_fit = fit;
                }
            }
        }

        if best_fit.is_none() {
            None
        } else {
            Some((best_rect, best_fit.is_rotated()))
        }
    }

    fn find_placement_best_short_side_fit(
        &self,
        cut_piece: &CutPieceWithId,
        prefer_rotated: bool,
    ) -> Option<(Rect, bool)> {
        let mut best_rect = Rect::default();
        let mut best_short_side_fit = std::usize::MAX;
        let mut best_long_side_fit = std::usize::MAX;
        let mut best_fit = Fit::None;

        for free_rect in &self.free_rects {
            let fit = free_rect.fit_cut_piece(self.pattern_direction, cut_piece, prefer_rotated);
            if fit.is_upright() {
                let leftover_horiz =
                    (free_rect.width as isize - cut_piece.width as isize).abs() as usize;
                let leftover_vert =
                    (free_rect.length as isize - cut_piece.length as isize).abs() as usize;
                let short_side_fit = cmp::min(leftover_horiz, leftover_vert);
                let long_side_fit = cmp::max(leftover_horiz, leftover_vert);

                if short_side_fit < best_short_side_fit
                    || (short_side_fit == best_short_side_fit && long_side_fit < best_long_side_fit)
                {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.width;
                    best_rect.length = cut_piece.length;
                    best_short_side_fit = short_side_fit;
                    best_long_side_fit = long_side_fit;
                    best_fit = fit;
                }
            } else if fit.is_rotated() {
                let leftover_horiz =
                    (free_rect.width as isize - cut_piece.length as isize).abs() as usize;
                let leftover_vert =
                    (free_rect.length as isize - cut_piece.width as isize).abs() as usize;
                let short_side_fit = cmp::min(leftover_horiz, leftover_vert);
                let long_side_fit = cmp::max(leftover_horiz, leftover_vert);

                if short_side_fit < best_short_side_fit
                    || (short_side_fit == best_short_side_fit && long_side_fit < best_long_side_fit)
                {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.length;
                    best_rect.length = cut_piece.width;
                    best_short_side_fit = short_side_fit;
                    best_long_side_fit = long_side_fit;
                    best_fit = fit;
                }
            }
        }

        if best_fit.is_none() {
            None
        } else {
            Some((best_rect, best_fit.is_rotated()))
        }
    }

    fn find_placement_best_long_side_fit(
        &self,
        cut_piece: &CutPieceWithId,
        prefer_rotated: bool,
    ) -> Option<(Rect, bool)> {
        let mut best_rect = Rect::default();
        let mut best_short_side_fit = std::usize::MAX;
        let mut best_long_side_fit = std::usize::MAX;
        let mut best_fit = Fit::None;

        for free_rect in &self.free_rects {
            let fit = free_rect.fit_cut_piece(self.pattern_direction, cut_piece, prefer_rotated);
            if fit.is_upright() {
                let leftover_horiz =
                    (free_rect.width as isize - cut_piece.width as isize).abs() as usize;
                let leftover_vert =
                    (free_rect.length as isize - cut_piece.length as isize).abs() as usize;
                let short_side_fit = cmp::min(leftover_horiz, leftover_vert);
                let long_side_fit = cmp::max(leftover_horiz, leftover_vert);

                if long_side_fit < best_long_side_fit
                    || (long_side_fit == best_long_side_fit && short_side_fit < best_short_side_fit)
                {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.width;
                    best_rect.length = cut_piece.length;
                    best_short_side_fit = short_side_fit;
                    best_long_side_fit = long_side_fit;
                    best_fit = fit;
                }
            } else if fit.is_rotated() {
                let leftover_horiz =
                    (free_rect.width as isize - cut_piece.length as isize).abs() as usize;
                let leftover_vert =
                    (free_rect.length as isize - cut_piece.width as isize).abs() as usize;
                let short_side_fit = cmp::min(leftover_horiz, leftover_vert);
                let long_side_fit = cmp::max(leftover_horiz, leftover_vert);

                if long_side_fit < best_long_side_fit
                    || (long_side_fit == best_long_side_fit && short_side_fit < best_short_side_fit)
                {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.length;
                    best_rect.length = cut_piece.width;
                    best_short_side_fit = short_side_fit;
                    best_long_side_fit = long_side_fit;
                    best_fit = fit;
                }
            }
        }

        if best_fit.is_none() {
            None
        } else {
            Some((best_rect, best_fit.is_rotated()))
        }
    }

    fn find_placement_best_area_fit(
        &self,
        cut_piece: &CutPieceWithId,
        prefer_rotated: bool,
    ) -> Option<(Rect, bool)> {
        let mut best_rect = Rect::default();
        let mut best_area_fit = std::u64::MAX;
        let mut best_short_side_fit = std::u64::MAX;
        let mut best_fit = Fit::None;

        for free_rect in &self.free_rects {
            let free_rect_area = free_rect.width as u64 * free_rect.length as u64;
            let cut_piece_area = cut_piece.width as u64 * cut_piece.length as u64;

            if cut_piece_area > free_rect_area {
                continue;
            }

            let area_fit = free_rect_area - cut_piece_area;

            let fit = free_rect.fit_cut_piece(self.pattern_direction, cut_piece, prefer_rotated);
            if fit.is_upright() {
                let leftover_horiz = (free_rect.width as i64 - cut_piece.width as i64).abs() as u64;
                let leftover_vert =
                    (free_rect.length as i64 - cut_piece.length as i64).abs() as u64;
                let short_side_fit = cmp::min(leftover_horiz, leftover_vert);

                if area_fit < best_area_fit
                    || (area_fit == best_area_fit && short_side_fit < best_short_side_fit)
                {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.width;
                    best_rect.length = cut_piece.length;
                    best_area_fit = area_fit;
                    best_short_side_fit = short_side_fit;
                    best_fit = fit;
                }
            } else if fit.is_rotated() {
                let leftover_horiz =
                    (free_rect.width as i64 - cut_piece.length as i64).abs() as u64;
                let leftover_vert = (free_rect.length as i64 - cut_piece.width as i64).abs() as u64;
                let short_side_fit = cmp::min(leftover_horiz, leftover_vert);

                if area_fit < best_area_fit
                    || (area_fit == best_area_fit && short_side_fit < best_short_side_fit)
                {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.length;
                    best_rect.length = cut_piece.width;
                    best_area_fit = area_fit;
                    best_short_side_fit = short_side_fit;
                    best_fit = fit;
                }
            }
        }

        if best_fit.is_none() {
            None
        } else {
            Some((best_rect, best_fit.is_rotated()))
        }
    }

    fn find_placement_contact_point(
        &self,
        cut_piece: &CutPieceWithId,
        prefer_rotated: bool,
    ) -> Option<(Rect, bool)> {
        let mut best_rect = Rect::default();
        let mut best_contact_score = 0;
        let mut best_fit = Fit::None;

        for free_rect in &self.free_rects {
            let fit = free_rect.fit_cut_piece(self.pattern_direction, cut_piece, prefer_rotated);
            if fit.is_upright() {
                let score = self.contact_point_score(
                    free_rect.x,
                    free_rect.y,
                    cut_piece.width,
                    cut_piece.length,
                );
                if score > best_contact_score || best_fit.is_none() {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.width;
                    best_rect.length = cut_piece.length;
                    best_contact_score = score;
                    best_fit = fit;
                }
            } else if fit.is_rotated() {
                let score = self.contact_point_score(
                    free_rect.x,
                    free_rect.y,
                    cut_piece.length,
                    cut_piece.width,
                );
                if score > best_contact_score || best_fit.is_none() {
                    best_rect.x = free_rect.x;
                    best_rect.y = free_rect.y;
                    best_rect.width = cut_piece.length;
                    best_rect.length = cut_piece.width;
                    best_contact_score = score;
                    best_fit = fit;
                }
            }
        }

        if best_fit.is_none() {
            None
        } else {
            Some((best_rect, best_fit.is_rotated()))
        }
    }

    fn contact_point_score(&self, x: usize, y: usize, width: usize, length: usize) -> usize {
        let mut score = 0;

        if x == 0 || x + width == self.width {
            score += length;
        }

        if y == 0 || y + length == self.length {
            score += width;
        }

        // A positive blade separates all free spaces from placed
        // pieces. Only contact with the stock boundary can score.
        if self.blade_width > 0 {
            return score;
        }

        if let Some(index) = &self.contacts.0 {
            return score + index.score(x, y, x + width, y + length);
        }
        for cut_piece in &self.cut_pieces {
            let rect = &cut_piece.rect;
            if rect.x == x + width || rect.x + rect.width == x {
                score += common_interval_length(rect.y, rect.y + rect.length, y, y + length);
            }

            if rect.y == y + length || rect.y + rect.length == y {
                score += common_interval_length(rect.x, rect.x + rect.width, x, x + width);
            }
        }

        score
    }

    // The clearance of a new piece is identical for every free
    // rectangle it intersects. Clip it at the stock edges once.
    fn with_clearance(&self, rect: Rect) -> Rect {
        let x = rect.x.saturating_sub(self.blade_width);
        let y = rect.y.saturating_sub(self.blade_width);
        let right = (rect.x + rect.width)
            .saturating_add(self.blade_width)
            .min(self.width);
        let bottom = (rect.y + rect.length)
            .saturating_add(self.blade_width)
            .min(self.length);
        Rect {
            x,
            y,
            width: right - x,
            length: bottom - y,
        }
    }

    fn split_free_rect(&mut self, free_rect_index: usize, rect: Rect) -> bool {
        let free_rect = self.free_rects[free_rect_index];
        // Check if rects intersect
        if rect.x >= free_rect.x + free_rect.width
            || rect.x + rect.width <= free_rect.x
            || rect.y >= free_rect.y + free_rect.length
            || rect.y + rect.length <= free_rect.y
        {
            return false;
        }

        if rect.x < free_rect.x + free_rect.width && rect.x + rect.width > free_rect.x {
            // New rect above
            if rect.y > free_rect.y && rect.y < free_rect.y + free_rect.length {
                let mut new_rect = free_rect;
                new_rect.length = rect.y - new_rect.y;
                self.free_rects.push(new_rect);
            }

            // New rect below
            if rect.y + rect.length < free_rect.y + free_rect.length {
                let mut new_rect = free_rect;
                new_rect.y = rect.y + rect.length;
                new_rect.length = free_rect.y + free_rect.length - rect.y - rect.length;
                self.free_rects.push(new_rect);
            }
        }

        if rect.y < free_rect.y + free_rect.length && rect.y + rect.length > free_rect.y {
            // New rect to the left
            if rect.x > free_rect.x && rect.x < free_rect.x + free_rect.width {
                let mut new_rect = free_rect;
                new_rect.width = rect.x - new_rect.x;
                self.free_rects.push(new_rect);
            }

            // New rect to the right
            if rect.x + rect.width < free_rect.x + free_rect.width {
                let mut new_rect = free_rect;
                new_rect.x = rect.x + rect.width;
                new_rect.width = free_rect.x + free_rect.width - rect.x - rect.width;
                self.free_rects.push(new_rect);
            }
        }

        // Remove original free rect that was split.
        self.free_rects.swap_remove(free_rect_index);
        true
    }

    fn carve(&mut self, padded: Rect) {
        let n = self.free_rects.len();
        if n < 10 {
            let mut first_change = n;
            for i in (0..n).rev() {
                if self.split_free_rect(i, padded) {
                    first_change = i;
                }
            }
            self.prune_free_rects(first_change);
            return;
        }

        // swap_remove replaces the split slot and may shorten the
        // original list. Later splits can append into any vacated slot.
        let mut tail = n;
        let mut changed = SmallVec::<[usize; 8]>::new();
        for i in (0..n).rev() {
            if self.split_free_rect(i, padded) {
                tail = tail.min(self.free_rects.len());
                changed.push(i);
            }
        }

        // Only the split slots and the tail may hold new rectangles.
        // Preserve the reverse scan and swap order (including ties).
        // A fragment cannot contain an unchanged space: its parent
        // would have contained that space before the cut.
        let mut slots = changed.as_slice();
        while matches!(slots.first(), Some(&i) if i >= tail) {
            slots = &slots[1..];
        }
        let mut seen = 0;
        for i in (0..self.free_rects.len()).rev() {
            let new_slot = slots.get(seen) == Some(&i);
            if i >= tail || new_slot {
                seen += new_slot as usize;
                self.prune_against(i, i + 1);
            } else {
                let space = self.free_rects[i];
                for j in (tail..self.free_rects.len()).rev() {
                    if space.contains(&self.free_rects[j]) {
                        self.free_rects.swap_remove(j);
                    }
                }
                for &j in &slots[..seen] {
                    if j < self.free_rects.len() && space.contains(&self.free_rects[j]) {
                        self.free_rects.swap_remove(j);
                    }
                }
            }
        }
    }

    #[inline]
    fn prune_against(&mut self, i: usize, first: usize) {
        for j in (first..self.free_rects.len()).rev() {
            if self.free_rects[j].contains(&self.free_rects[i]) {
                self.free_rects.swap_remove(i);
            } else if self.free_rects[i].contains(&self.free_rects[j]) {
                self.free_rects.swap_remove(j);
            }
        }
    }

    // Remove free rects that are contained by other free rects.
    fn prune_free_rects(&mut self, first_change: usize) {
        // The prefix before the first split has not moved. Its spaces
        // were already maximal, so no pair in that prefix can contain
        // one another. Keep the old scan and swap order everywhere else.
        for i in (0..self.free_rects.len()).rev() {
            self.prune_against(i, (i + 1).max(first_change));
        }
    }

    fn make_free_rects_disjoint(&mut self) {
        let length = self.free_rects.len();
        'outer: for i in (0..length).rev() {
            for j in (i + 1..length).rev() {
                // It's possible that self.free_rects gets smaller
                // so we must check we haven't iterated too far.
                if j >= self.free_rects.len() {
                    break;
                }
                if i >= self.free_rects.len() {
                    break 'outer;
                }

                if self.free_rects[i].width as u64 * self.free_rects[i].length as u64
                    > self.free_rects[j].width as u64 * self.free_rects[j].length as u64
                {
                    let rect = self.free_rects[i];
                    self.split_free_rect(j, self.with_clearance(rect));
                } else {
                    let rect = self.free_rects[j];
                    self.split_free_rect(i, self.with_clearance(rect));
                }
            }
        }
    }
}

impl From<MaxRectsBin> for ResultStockPiece {
    fn from(mut bin: MaxRectsBin) -> Self {
        bin.make_free_rects_disjoint();
        Self {
            width: bin.width,
            length: bin.length,
            pattern_direction: bin.pattern_direction,
            cut_pieces: bin.cut_pieces.iter().map(Into::into).collect(),
            waste_pieces: bin.free_rects.into_vec(),
            price: bin.price,
        }
    }
}

/// Returns 0 if the two intervals i1 and i2 are disjoint, or the length of their overlap otherwise.
fn common_interval_length(start1: usize, end1: usize, start2: usize, end2: usize) -> usize {
    if end1 < start2 || end2 < start1 {
        0
    } else {
        cmp::min(end1, end2) - cmp::max(start1, start2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitness_pruning_requires_exact_quarter_areas() {
        let piece = CutPieceWithId {
            id: 0,
            external_id: None,
            width: 49_000_000,
            length: 49_000_000,
            can_rotate: false,
            pattern_direction: PatternDirection::None,
        };
        for side in [50_000_000, 100_000_000] {
            let bin = MaxRectsBin::new(side, side, 1, PatternDirection::None, 0);
            assert!(bin.can_improve_fitness(&piece, 1.0));
        }
    }

    #[test]
    fn pruning_changed_spaces_matches_a_full_scan_including_order() {
        let edges = |r: &Rect| (r.x, r.y, r.width, r.length);
        for gap in [0, 1, 7] {
            for heuristic in MaxRectsBin::possible_heuristics() {
                let mut bin = MaxRectsBin::new(280, 475, gap, PatternDirection::None, 0);
                for i in 0..96 {
                    let piece = CutPieceWithId {
                        id: i,
                        external_id: None,
                        width: 7 + 37 * i % 80,
                        length: 10 + 43 * i % 110,
                        can_rotate: i % 3 != 0,
                        pattern_direction: PatternDirection::None,
                    };
                    // Check the wall-only score against a scan of all
                    // touching intervals, including bins after removal.
                    let mut reference = bin.clone();
                    reference.blade_width = 0;
                    for space in &bin.free_rects {
                        let score = |b: &MaxRectsBin| {
                            b.contact_point_score(space.x, space.y, space.width, space.length)
                        };
                        assert_eq!(score(&bin), score(&reference));
                    }
                    let mut full = bin.clone();
                    if !bin.insert_cut_piece_with_heuristic(&piece, &heuristic) {
                        continue;
                    }
                    let padded = full.with_clearance(bin.cut_pieces.last().unwrap().rect);
                    for j in (0..full.free_rects.len()).rev() {
                        full.split_free_rect(j, padded);
                    }
                    full.prune_free_rects(0);
                    assert!(bin
                        .free_rects
                        .iter()
                        .map(edges)
                        .eq(full.free_rects.iter().map(edges)));
                    if i % 7 == 3 {
                        let drop = bin.cut_pieces[0].clone();
                        bin.remove_cut_pieces(std::iter::once(drop));
                    }
                }
            }
        }
    }

    #[test]
    fn sparse_pruning_keeps_the_same_order_on_fragmented_boards() {
        let edges = |r: &Rect| (r.x, r.y, r.width, r.length);
        for gap in [0, 3, 10] {
            for heuristic in MaxRectsBin::possible_heuristics() {
                let mut bin = MaxRectsBin::new(2200, 2410, gap, PatternDirection::None, 0);
                let mut high = 0;
                let mut indexed = false;
                for i in 0..500 {
                    let piece = CutPieceWithId {
                        id: i,
                        external_id: None,
                        width: 15 + (71 * i + 17) % 161,
                        length: 10 + (43 * i + i / 3) % 192,
                        can_rotate: i % 4 != 0,
                        pattern_direction: PatternDirection::None,
                    };
                    let mut full = bin.clone();
                    if !bin.insert_cut_piece_with_heuristic(&piece, &heuristic) {
                        continue;
                    }
                    let padded = full.with_clearance(bin.cut_pieces.last().unwrap().rect);
                    for j in (0..full.free_rects.len()).rev() {
                        full.split_free_rect(j, padded);
                    }
                    full.prune_free_rects(0);
                    high = high.max(bin.free_rects.len());
                    if bin.contacts.0.is_some() {
                        indexed = true;
                        let reference = bin.clone();
                        assert!(reference.contacts.0.is_none());
                        for fr in bin.free_rects.iter().step_by(19) {
                            let score = |b: &MaxRectsBin| {
                                b.contact_point_score(fr.x, fr.y, fr.width, fr.length)
                            };
                            assert_eq!(score(&bin), score(&reference));
                        }
                    }
                    assert!(bin
                        .free_rects
                        .iter()
                        .map(edges)
                        .eq(full.free_rects.iter().map(edges)));
                    if i % 9 == 4 {
                        let drop = bin.cut_pieces[i % bin.cut_pieces.len()].clone();
                        bin.remove_cut_pieces(std::iter::once(drop));
                    }
                }
                assert!(high > 100);
                assert_eq!(
                    indexed,
                    gap == 0 && matches!(heuristic.0, FreeRectChoiceHeuristic::ContactPointRule)
                );
            }
        }
    }

    #[test]
    fn remove_cut_pieces() {
        let cut_pieces = &[
            CutPieceWithId {
                id: 0,
                external_id: None,
                width: 10,
                length: 10,
                pattern_direction: PatternDirection::None,
                can_rotate: false,
            },
            CutPieceWithId {
                id: 1,
                external_id: None,
                width: 10,
                length: 10,
                pattern_direction: PatternDirection::None,
                can_rotate: false,
            },
            CutPieceWithId {
                id: 2,
                external_id: None,
                width: 10,
                length: 10,
                pattern_direction: PatternDirection::None,
                can_rotate: false,
            },
            CutPieceWithId {
                id: 3,
                external_id: None,
                width: 10,
                length: 10,
                pattern_direction: PatternDirection::None,
                can_rotate: false,
            },
        ];

        let heuristic = MaxRectsBin::possible_heuristics()[0];

        let mut bin = MaxRectsBin::new(48, 96, 1, PatternDirection::None, 0);
        cut_pieces.iter().for_each(|cut_piece| {
            bin.insert_cut_piece_with_heuristic(cut_piece, &heuristic);
        });

        assert_eq!(bin.cut_pieces().len(), 4);

        let cut_pieces_to_remove = [
            UsedCutPiece {
                id: 1,
                external_id: None,
                rect: Default::default(),
                pattern_direction: PatternDirection::None,
                is_rotated: false,
                can_rotate: false,
            },
            UsedCutPiece {
                id: 3,
                external_id: None,
                rect: Default::default(),
                pattern_direction: PatternDirection::None,
                is_rotated: false,
                can_rotate: false,
            },
        ];

        bin.remove_cut_pieces(cut_pieces_to_remove.iter());

        assert_eq!(bin.cut_pieces().len(), 2);
        assert_eq!(bin.cut_pieces().next().unwrap().id, 0);
        assert_eq!(bin.cut_pieces().nth(1).unwrap().id, 2);
    }

    #[test]
    fn bin_matches_stock_piece() {
        let bin = MaxRectsBin {
            width: 48,
            length: 96,
            blade_width: 1,
            pattern_direction: PatternDirection::None,
            contacts: Contacts::default(),
            cut_pieces: Default::default(),
            free_rects: Default::default(),
            price: 0,
        };

        let stock_piece = StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(20),
        };

        assert!(bin.matches_stock_piece(&stock_piece));
    }

    #[test]
    fn bin_does_not_match_stock_pieces() {
        let bin = MaxRectsBin {
            width: 48,
            length: 96,
            blade_width: 1,
            pattern_direction: PatternDirection::None,
            contacts: Contacts::default(),
            cut_pieces: Default::default(),
            free_rects: Default::default(),
            price: 0,
        };

        let stock_pieces = &[
            StockPiece {
                width: 10,
                length: 96,
                pattern_direction: PatternDirection::None,
                price: 0,
                quantity: Some(20),
            },
            StockPiece {
                width: 48,
                length: 10,
                pattern_direction: PatternDirection::None,
                price: 0,
                quantity: Some(20),
            },
            StockPiece {
                width: 48,
                length: 96,
                pattern_direction: PatternDirection::ParallelToLength,
                price: 0,
                quantity: Some(20),
            },
            StockPiece {
                width: 48,
                length: 96,
                pattern_direction: PatternDirection::None,
                price: 10,
                quantity: Some(20),
            },
        ];

        stock_pieces
            .iter()
            .for_each(|stock_piece| assert!(!bin.matches_stock_piece(&stock_piece)))
    }
}
