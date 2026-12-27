//! Search profiles for the skyline beam. Each trial has a fixed
//! width, a ranking guide, an axis choice and a placement restriction.
//! A trial can only win on a complete packing within the target.

use super::{Focus, Guide};

pub(super) type Trial = (usize, Guide, bool, Focus);

/// Narrow beams try the lowest gap early. A single tight page,
/// a pair of pages and a long order favor different decisions about
/// which gaps to close. Search first relative to the narrower axis.
pub(super) fn quick(slicing: bool, target: usize, n: usize, short: bool) -> &'static [Trial] {
    use Focus::*;
    use Guide::*;
    match (slicing, target) {
        (false, 1) => &[
            (3, Compact, false, SpanLowest),
            (4, Balanced, true, SpanLowest),
            (16, Tight, false, StartLowest),
            (6, Waste, true, StartLowest),
            (32, Density, true, StartLowest),
        ],
        (false, 2) => &[
            (4, Compact, false, SpanLowest),
            (3, Coverage, false, SpanLowest),
            (4, Balanced, false, CloseGaps),
            (16, Density, true, SpanLowest),
        ],
        (false, _) if n <= 24 => &[
            (3, Compact, false, Any),
            (6, Fill, false, SpanLowest),
            (12, Density, false, CloseGaps),
            (3, Fill, true, SpanLowest),
        ],
        (false, _) if n <= 32 && short => &[
            (6, Waste, false, CloseGaps),
            (3, Waste, true, CloseGaps),
            (8, Density, false, SpanLowest),
        ],
        (false, _) if short => &[
            (4, Waste, true, Any),
            (2, Coverage, false, StartLowest),
            (16, Balanced, false, SpanLowest),
            (4, Compact, true, StartLowest),
            (8, Fill, false, CloseGaps),
        ],
        (false, _) => &[
            (4, Waste, true, Any),
            (16, Balanced, false, SpanLowest),
            (3, Edge, false, StartLowest),
            (2, Coverage, false, StartLowest),
            (3, Waste, true, CloseGaps),
            (8, Fill, false, CloseGaps),
            (6, Balanced, false, StartLowest),
            (3, Fill, false, SpanLowest),
            (8, Density, false, CloseGaps),
        ],
        (true, 1) => &[
            (2, Shelf, false, SpanLowest),
            (2, Density, false, CloseGaps),
            (24, Balanced, false, SpanLowest),
            (32, Waste, false, Any),
        ],
        (true, 2) => &[
            (4, Balanced, false, SpanLowest),
            (16, Compact, false, SpanLowest),
            (2, Coverage, false, StartLowest),
            (2, Balanced, true, SpanLowest),
        ],
        (true, _) if n <= 24 => &[
            (3, Tight, false, StartLowest),
            (8, Coverage, false, Any),
            (12, Waste, false, CloseGaps),
            (16, Tight, false, SpanLowest),
        ],
        (true, _) => &[
            (2, Fill, false, SpanLowest),
            (3, Density, true, StartLowest),
            (24, Edge, false, CloseGaps),
            (32, Coverage, false, CloseGaps),
            (12, Coverage, false, Any),
            (3, Coverage, false, SpanLowest),
            (16, Waste, false, CloseGaps),
        ],
    }
}

/// Wider passes keep the original sheet axes. On free layouts, some
/// guides additionally keep a cuttable frontier to explore different
/// placements. A repair always requires a complete cut tree.
#[derive(Clone, Copy)]
pub(super) enum Frontier {
    Free,
    Cuttable,
    OneSheet,
    SmallSheet,
}

use Frontier::*;
use Guide::*;

pub(super) const SLICING: &[(usize, Guide, bool, Frontier)] = &[
    (6, Waste, false, Cuttable),
    (24, Waste, false, Cuttable),
    (12, Waste, false, Cuttable),
    (12, Edge, false, Cuttable),
    (32, Edge, true, Cuttable),
    (32, Coverage, false, Cuttable),
    (32, Waste, false, Cuttable),
    (128, Compact, false, Cuttable),
    (96, Edge, true, Cuttable),
    (128, Fill, false, Cuttable),
    (128, Shelf, false, Cuttable),
    (128, Density, false, Cuttable),
    (48, Edge, true, Cuttable),
    (128, Edge, true, Cuttable),
    (512, Compact, false, Cuttable),
    (512, Edge, false, Cuttable),
];
pub(super) const FREE: &[(usize, Guide, bool, Frontier)] = &[
    (3, Compact, false, Free),
    (6, Waste, false, Free),
    (3, Coverage, false, Free),
    (24, Shelf, false, OneSheet),
    (6, Compact, false, Free),
    (4, Shelf, true, Cuttable),
    (16, Waste, false, Free),
    (128, Coverage, false, Free),
    (128, Waste, true, Free),
    (48, Waste, false, Free),
    (48, Density, false, Cuttable),
    (48, Edge, true, Cuttable),
    (128, Density, false, Cuttable),
    (128, Fill, false, Cuttable),
    (128, Shelf, false, Cuttable),
    (128, Edge, true, Cuttable),
    // A tight single sheet can need a narrow gap left open for
    // several levels. Widen only this last short, transposed search.
    (1024, Coverage, true, SmallSheet),
];
pub(super) const FEED: &[(usize, Guide, bool, Frontier)] = &[
    (12, Edge, true, Free),
    (6, Waste, false, Free),
    (12, Compact, false, Free),
    (64, Coverage, false, Free),
    (24, Density, false, Free),
    (48, Compact, true, Free),
];
pub(super) const REPAIR: &[(usize, Guide, bool, Frontier)] = &[
    (32, Compact, false, Cuttable),
    (32, Shelf, true, Cuttable),
    (32, Coverage, true, Cuttable),
    (96, Coverage, true, Cuttable),
    (48, Shelf, false, Cuttable),
    (64, Tight, true, Cuttable),
    (48, Edge, true, Cuttable),
    (128, Fill, false, Cuttable),
    (128, Shelf, false, Cuttable),
    (256, Compact, false, Cuttable),
];

/// Re-evaluate the loads with the end of one or more pages restricted
/// to the next cheaper band. Try several low-valley and balanced
/// guides first to reserve room for short end loads. All coordinates
/// return to the table frame.
pub(super) const FILM: &[Trial] = &{
    use Focus::*;
    [
        (8, Balanced, false, Any),
        (32, Balanced, false, SpanLowest),
        (48, Balanced, false, StartLowest),
        (12, Shelf, true, StartLowest),
        (32, Coverage, false, CloseGaps),
        (32, Coverage, true, StartLowest),
        (32, Edge, false, StartLowest),
        (8, Waste, false, Any),
        (16, Compact, false, Any),
        (24, Coverage, false, Any),
        (96, Edge, false, Any),
        (192, Edge, false, CloseGaps),
        (32, Edge, false, CloseGaps),
        (48, Waste, false, Any),
        (64, Shelf, false, Any),
        (128, Compact, false, Any),
    ]
};

/// At high utilization, the best guide differs for one full sheet,
/// the last pair, and multi-sheet orders. Keep the narrow axis first.
pub(super) fn deep(slicing: bool, target: usize) -> &'static [Trial] {
    use Focus::*;
    use Guide::*;
    match (slicing, target) {
        (false, 1) => &[
            (12, Waste, true, SpanLowest),
            (8, Balanced, true, CloseGaps),
            (96, Shelf, false, StartLowest),
            (64, Edge, false, CloseGaps),
            (192, Tight, true, Any),
        ],
        (false, _) => &[(4, Edge, false, CloseGaps)],
        (true, 1) => &[
            (16, Balanced, false, StartLowest),
            (96, Coverage, true, CloseGaps),
            (128, Tight, false, CloseGaps),
            (96, Balanced, false, StartLowest),
            (32, Compact, false, Any),
            (96, Fill, false, Any),
            (256, Balanced, true, StartLowest),
        ],
        (true, 2) => &[(12, Shelf, false, SpanLowest)],
        (true, _) => &[(192, Tight, false, SpanLowest)],
    }
}
