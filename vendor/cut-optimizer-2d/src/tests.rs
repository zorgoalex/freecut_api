use super::*;

static STOCK_PIECES: &[StockPiece] = &[
    StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    },
    StockPiece {
        width: 48,
        length: 120,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    },
];

static CUT_PIECES: &[CutPiece] = &[
    CutPiece {
        quantity: 1,
        external_id: Some(1),
        width: 10,
        length: 30,
        pattern_direction: PatternDirection::None,
        can_rotate: true,
    },
    CutPiece {
        quantity: 1,
        external_id: Some(2),
        width: 20,
        length: 30,
        pattern_direction: PatternDirection::None,
        can_rotate: true,
    },
    CutPiece {
        quantity: 1,
        external_id: Some(3),
        width: 30,
        length: 30,
        pattern_direction: PatternDirection::None,
        can_rotate: true,
    },
    CutPiece {
        quantity: 1,
        external_id: Some(4),
        width: 40,
        length: 30,
        pattern_direction: PatternDirection::None,
        can_rotate: true,
    },
];

fn sanity_check_solution(solution: &Solution, num_cut_pieces: usize) {
    let stock_pieces = &solution.stock_pieces;

    assert!(solution.fitness <= 1.0);

    // The number of result cut pieces should match the number of input cut pieces.
    assert_eq!(
        stock_pieces
            .iter()
            .map(|sp| sp.cut_pieces.len())
            .sum::<usize>(),
        num_cut_pieces
    );

    for stock_piece in stock_pieces {
        for cut_piece in &stock_piece.cut_pieces {
            assert_eq!(stock_piece.pattern_direction, cut_piece.pattern_direction);
            let stock_piece_area = stock_piece.width * stock_piece.length;
            let cut_piece_area = stock_piece
                .cut_pieces
                .iter()
                .map(|cp| cp.width * cp.length)
                .sum::<usize>();
            let waste_piece_area = stock_piece
                .waste_pieces
                .iter()
                .map(|wp| wp.width * wp.length)
                .sum::<usize>();

            // Make sure the stock piece is big enough for the cut pieces and waste pieces.
            assert!(stock_piece_area >= cut_piece_area + waste_piece_area);
        }

        let rects: Vec<Rect> = stock_piece
            .cut_pieces
            .iter()
            .map(|cp| cp.into())
            .chain(stock_piece.waste_pieces.iter().cloned())
            .collect();

        // Assert that all cut pieces and waste pieces are disjoint.
        for i in (0..rects.len()).rev() {
            for j in (i + 1..rects.len()).rev() {
                assert!(!rects[j].contains(&rects[i]));
                assert!(!rects[i].contains(&rects[j]));
            }
        }
    }
}

#[test]
fn guillotine() {
    let solution = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_pieces(CUT_PIECES.iter().cloned().collect::<Vec<_>>())
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, CUT_PIECES.len());
}

#[test]
fn best_fit_assignment_never_increases_sheet_count() {
    // V60-lite: build_guillotine_heuristic now evaluates BOTH first-fit and
    // best-fit bin assignment and keeps both candidate sets. Adding the best-fit
    // candidates must never raise the minimum sheet count vs first-fit alone
    // (pick_best_candidate selects the fewest sheets), and best-fit must place
    // every piece. This is the zero-regression guarantee behind V60-lite.

    let mut pieces = Vec::new();
    let mut id = 0usize;
    for (w, l, qty) in [
        (20usize, 30usize, 6usize),
        (18, 18, 8),
        (40, 25, 4),
        (12, 50, 5),
    ] {
        for _ in 0..qty {
            id += 1;
            pieces.push(CutPiece {
                quantity: 1,
                external_id: Some(id),
                width: w,
                length: l,
                pattern_direction: PatternDirection::None,
                can_rotate: true,
            });
        }
    }

    let mut optimizer = Optimizer::new();
    optimizer
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_pieces(pieces)
        .set_cut_width(1)
        .set_random_seed(1);

    let reference = reference_constructions::<GuillotineBin>(&optimizer);
    let count = GuillotineBin::possible_heuristics().len();
    assert_eq!(reference.len(), count * 2);
    let min_bins_for = |solutions: &[Solution]| -> usize {
        solutions
            .iter()
            .map(|s| {
                assert!(s.fitness >= 0.0);
                let placed: usize = s.stock_pieces.iter().map(|b| b.cut_pieces.len()).sum();
                assert_eq!(placed, optimizer.cut_pieces.len());
                s.stock_pieces.len()
            })
            .min()
            .unwrap()
    };
    let ff = min_bins_for(&reference[..count]);
    let bf = min_bins_for(&reference[count..]);

    // Keeping both candidate sets can only lower (or equal) the sheet count.
    let combined = ff.min(bf);
    assert!(
        combined <= ff,
        "best-fit assignment must never regress the minimum sheet count"
    );

    // The construction builder exposes exactly that combined minimum.
    let builder_min = optimizer
        .build_guillotine_heuristic()
        .iter()
        .map(|s| s.stock_pieces.len())
        .min()
        .expect("builder returns at least one solution");
    assert_eq!(builder_min, combined);
}

#[test]
fn guillotine_rotate() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 1);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 1);
    assert_eq!(
        cut_pieces[0],
        ResultCutPiece {
            external_id: Some(1),
            x: 0,
            y: 0,
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::None,
            is_rotated: true,
        }
    );
}

#[test]
fn guillotine_rotate_pattern() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::ParallelToWidth,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::ParallelToLength,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 1);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 1);
    assert_eq!(
        cut_pieces[0],
        ResultCutPiece {
            external_id: Some(1),
            x: 0,
            y: 0,
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::ParallelToWidth,
            is_rotated: true,
        }
    );
}

#[test]
fn guillotine_non_fitting_cut_piece_can_rotate() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 10,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn guillotine_non_fitting_cut_piece_no_rotate() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn guillotine_non_fitting_cut_piece_no_rotate_pattern() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::ParallelToWidth,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::ParallelToLength,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn guillotine_non_fitting_cut_piece_mismatched_pattern() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 100,
            length: 100,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::ParallelToWidth,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn guillotine_no_allow_mixed_stock_sizes() {
    let solution = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(2),
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);

    assert_eq!(solution.stock_pieces.len(), 2);
    for stock_piece in solution.stock_pieces {
        // Since we aren't allowing mixed sizes,
        // all stock pieces will need to be 120 long.
        assert_eq!(stock_piece.length, 120)
    }
}

#[test]
fn guillotine_different_stock_piece_prices() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 1,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            // Maker the 48x120 stock piece more expensive than (2) 48x96 pieces.
            price: 3,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 48,
            length: 50,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(2),
            width: 48,
            length: 50,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);

    // A single 48x120 stock piece could be used, but since we've set (2) 48x96 pieces to
    // be a lower price than (1) 48x120, it should use (2) 48x96 pieces instead.
    assert_eq!(solution.stock_pieces.len(), 2);
    for stock_piece in solution.stock_pieces {
        assert_eq!(stock_piece.length, 96)
    }
}

#[test]
fn guillotine_same_stock_piece_prices() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 48,
            length: 50,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(2),
            width: 48,
            length: 50,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);

    assert_eq!(solution.stock_pieces.len(), 1);
    assert_eq!(solution.stock_pieces[0].length, 120)
}

#[test]
fn guillotine_stock_quantity_too_low() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {});

    assert!(
        result.is_err(),
        "should fail because stock quantity is too low"
    );
}

#[test]
fn guillotine_stock_quantity_1() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: None,
            width: 10,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 1);
}

#[test]
fn guillotine_stock_quantity_2() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(2),
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 10,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);
}

#[test]
fn guillotine_stock_quantity_multiple() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(2),
        })
        .add_stock_piece(StockPiece {
            width: 64,
            length: 192,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: None,
            width: 64,
            length: 192,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(0)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 3);
}

#[test]
fn guillotine_one_stock_piece_several_cut_pieces() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: None,
            width: 8,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 40,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 4,
            external_id: None,
            width: 20,
            length: 20,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: None,
            width: 40,
            length: 36,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(0)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 8);
}

#[test]
fn guillotine_stock_duplicate_cut_piece() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_stock_piece(StockPiece {
            width: 64,
            length: 192,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);
}

#[test]
fn guillotine_32_cut_pieces_on_1_stock_piece() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 32;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 10,
        length: 10,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 32);
}

#[test]
fn guillotine_32_cut_pieces_on_2_stock_piece_zero_cut_width() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 32;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 12,
        length: 12,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(0)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 32);
}

#[test]
fn guillotine_32_cut_pieces_on_2_stock_piece() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 32;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 12,
        length: 12,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 2);
}

#[test]
fn guillotine_64_cut_pieces_on_2_stock_pieces() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 64;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 10,
        length: 10,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 2);
    assert_eq!(stock_pieces[0].cut_pieces.len(), 32);
    assert_eq!(stock_pieces[1].cut_pieces.len(), 32);
}

#[test]
fn guillotine_random_cut_pieces() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::ParallelToWidth,
        price: 0,
        quantity: None,
    });
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::ParallelToLength,
        price: 0,
        quantity: None,
    });
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 120,
        pattern_direction: PatternDirection::ParallelToWidth,
        price: 0,
        quantity: None,
    });
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 120,
        pattern_direction: PatternDirection::ParallelToLength,
        price: 0,
        quantity: None,
    });

    let mut rng: StdRng = SeedableRng::seed_from_u64(1);

    let num_cut_pieces = 30;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: rng.gen_range(1..=48),
        length: rng.gen_range(1..=120),
        pattern_direction: if rng.gen_bool(0.5) {
            PatternDirection::ParallelToWidth
        } else {
            PatternDirection::ParallelToLength
        },
        can_rotate: true,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);
}

#[test]
fn nested() {
    let solution = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_pieces(CUT_PIECES.iter().cloned().collect::<Vec<_>>())
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, CUT_PIECES.len());

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), CUT_PIECES.len());
}

#[test]
fn nested_rotate() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 1);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 1);
    assert_eq!(
        cut_pieces[0],
        ResultCutPiece {
            external_id: Some(1),
            x: 0,
            y: 0,
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::None,
            is_rotated: true,
        }
    );
}

#[test]
fn nested_rotate_pattern() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::ParallelToWidth,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::ParallelToLength,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 1);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 1);
    assert_eq!(
        cut_pieces[0],
        ResultCutPiece {
            external_id: Some(1),
            x: 0,
            y: 0,
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::ParallelToWidth,
            is_rotated: true,
        }
    );
}

#[test]
fn nested_non_fitting_cut_piece_can_rotate() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 10,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn nested_non_fitting_cut_piece_no_rotate() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn nested_non_fitting_cut_piece_no_rotate_pattern() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 10,
            length: 11,
            pattern_direction: PatternDirection::ParallelToWidth,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::ParallelToLength,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn nested_non_fitting_cut_piece_mismatched_pattern() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 100,
            length: 100,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 11,
            length: 10,
            pattern_direction: PatternDirection::ParallelToWidth,
            can_rotate: true,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {});

    assert!(
        matches!(result, Err(Error::NoFitForCutPiece(_))),
        "should have returned Error::NoFitForCutPiece"
    )
}

#[test]
fn nested_no_allow_mixed_stock_sizes() {
    let solution = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(1),
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: Some(2),
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);

    assert_eq!(solution.stock_pieces.len(), 2);
    for stock_piece in solution.stock_pieces {
        // Since we aren't allowing mixed sizes,
        // all stock pieces will need to be 120 long.
        assert_eq!(stock_piece.length, 120)
    }
}

#[test]
fn nested_different_stock_piece_prices() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 1,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            // Maker the 48x120 stock piece more expensive than (2) 48x96 pieces.
            price: 3,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: Some(1),
            width: 48,
            length: 50,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);

    // A single 48x120 stock piece could be used, but since we've set (2) 48x96 pieces to
    // be a lower price than (1) 48x120, it should use (2) 48x96 pieces instead.
    assert_eq!(solution.stock_pieces.len(), 2);
    for stock_piece in solution.stock_pieces {
        assert_eq!(stock_piece.length, 96)
    }
}

#[test]
fn nested_same_stock_piece_prices() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: Some(1),
            width: 48,
            length: 50,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);

    assert_eq!(solution.stock_pieces.len(), 1);
    assert_eq!(solution.stock_pieces[0].length, 120)
}

#[test]
fn nested_stock_quantity_too_low() {
    let result = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {});

    assert!(
        result.is_err(),
        "should fail because stock quantity is too low"
    );
}

#[test]
fn nested_stock_quantity_1() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(1),
        })
        .add_cut_piece(CutPiece {
            quantity: 1,
            external_id: None,
            width: 10,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 1);
}

#[test]
fn nested_stock_quantity_2() {
    let solution = Optimizer::new()
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(2),
        })
        .add_cut_piece(CutPiece {
            quantity: 2,
            external_id: None,
            width: 10,
            length: 96,
            pattern_direction: PatternDirection::None,
            can_rotate: false,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, 2);
}

#[test]
fn nested_32_cut_pieces_on_1_stock_piece() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 32;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 10,
        length: 10,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 32);
}

#[test]
fn nested_32_cut_pieces_on_2_stock_piece_zero_cut_width() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 32;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 12,
        length: 12,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(0)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 1);
    let cut_pieces = &stock_pieces[0].cut_pieces;
    assert_eq!(cut_pieces.len(), 32);
}

#[test]
fn nested_32_cut_pieces_on_2_stock_piece() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 32;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 12,
        length: 12,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 2);
}

#[test]
fn nested_64_cut_pieces_on_2_stock_pieces() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: None,
    });

    let num_cut_pieces = 64;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: 10,
        length: 10,
        pattern_direction: PatternDirection::None,
        can_rotate: false,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);

    let stock_pieces = solution.stock_pieces;
    assert_eq!(stock_pieces.len(), 2);
    assert_eq!(stock_pieces[0].cut_pieces.len(), 32);
    assert_eq!(stock_pieces[1].cut_pieces.len(), 32);
}

#[test]
fn nested_random_cut_pieces() {
    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::ParallelToWidth,
        price: 0,
        quantity: None,
    });
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::ParallelToLength,
        price: 0,
        quantity: None,
    });
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 120,
        pattern_direction: PatternDirection::ParallelToWidth,
        price: 0,
        quantity: None,
    });
    optimizer.add_stock_piece(StockPiece {
        width: 48,
        length: 120,
        pattern_direction: PatternDirection::ParallelToLength,
        price: 0,
        quantity: None,
    });

    let mut rng: StdRng = SeedableRng::seed_from_u64(1);

    let num_cut_pieces = 30;

    optimizer.add_cut_piece(CutPiece {
        quantity: num_cut_pieces,
        external_id: Some(1),
        width: rng.gen_range(1..=48),
        length: rng.gen_range(1..=120),
        pattern_direction: if rng.gen_bool(0.5) {
            PatternDirection::ParallelToWidth
        } else {
            PatternDirection::ParallelToLength
        },
        can_rotate: true,
    });

    let solution = optimizer
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_nested(|_| {})
        .unwrap();

    sanity_check_solution(&solution, num_cut_pieces);
}

#[test]
fn add_equivalent_stock_pieces_sums_quantities() {
    let mut optimizer = Optimizer::new();
    optimizer
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(3),
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(6),
        });

    assert_eq!(optimizer.stock_pieces.len(), 1);
    assert_eq!(optimizer.stock_pieces[0].quantity, Some(9));
}

#[test]
fn add_equivalent_stock_pieces_with_none() {
    let mut optimizer = Optimizer::new();
    optimizer
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: Some(6),
        });

    assert_eq!(optimizer.stock_pieces.len(), 1);
    assert_eq!(optimizer.stock_pieces[0].quantity, None);
}

#[test]
fn stock_pieces_dec_quantity() {
    let mut stock_piece = StockPiece {
        width: 48,
        length: 96,
        pattern_direction: PatternDirection::None,
        price: 0,
        quantity: Some(10),
    };

    stock_piece.dec_quantity();

    assert_eq!(stock_piece.quantity, Some(9));

    stock_piece.quantity = None;
    stock_piece.dec_quantity();

    assert_eq!(stock_piece.quantity, None);
}

#[test]
fn guillotine_rotate_cut_pieces() {
    let mut optimizer = Optimizer::new();
    optimizer
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false);

    optimizer.add_cut_piece(CutPiece {
        quantity: 16,
        external_id: Some(1),
        width: 18,
        length: 24,
        pattern_direction: PatternDirection::None,
        can_rotate: true,
    });

    let result = optimizer.optimize_guillotine(|_| {});

    assert!(result.is_ok());
    if let Ok(solution) = result {
        assert_eq!(solution.stock_pieces.len(), 2);
        assert_eq!(solution.stock_pieces[0].length, 96);
    }
}

#[test]
fn nested_rotate_cut_pieces() {
    let mut optimizer = Optimizer::new();
    optimizer
        .add_stock_piece(StockPiece {
            width: 48,
            length: 96,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .add_stock_piece(StockPiece {
            width: 48,
            length: 120,
            pattern_direction: PatternDirection::None,
            price: 0,
            quantity: None,
        })
        .set_cut_width(1)
        .set_random_seed(1)
        .allow_mixed_stock_sizes(false);

    optimizer.add_cut_piece(CutPiece {
        quantity: 16,
        external_id: Some(1),
        width: 18,
        length: 24,
        pattern_direction: PatternDirection::None,
        can_rotate: true,
    });

    let result = optimizer.optimize_guillotine(|_| {});

    assert!(result.is_ok());
    if let Ok(solution) = result {
        assert_eq!(solution.stock_pieces.len(), 2);
        assert_eq!(solution.stock_pieces[0].length, 96);
    }
}

#[test]
fn pighetti_github_issue_12() {
    let mut optimizer = Optimizer::new();

    let plywood = StockPiece {
        quantity: Some(1),
        length: 2440,
        width: 1220,
        pattern_direction: PatternDirection::ParallelToLength,
        price: 130,
    };

    let cut_piece_a = CutPiece {
        quantity: 12,
        external_id: Some(1),
        length: 775,
        width: 150,
        can_rotate: false,
        pattern_direction: PatternDirection::ParallelToLength,
    };

    let cut_piece_b = CutPiece {
        quantity: 25,
        external_id: Some(1),
        length: 450,
        width: 100,
        can_rotate: false,
        pattern_direction: PatternDirection::ParallelToLength,
    };

    optimizer.add_stock_piece(plywood);
    optimizer.add_cut_piece(cut_piece_a);
    optimizer.add_cut_piece(cut_piece_b);
    optimizer.set_cut_width(2);
    optimizer.set_random_seed(1);

    let result = optimizer.optimize_guillotine(|_| {});

    assert!(result.is_ok());
    if let Ok(solution) = result {
        assert_eq!(solution.stock_pieces.len(), 1);
        sanity_check_solution(&solution, 37);
    }
}

#[test]
fn pighetti_github_issue_16() {
    let plywood = StockPiece {
        quantity: Some(2),
        length: 2440,
        width: 1220,
        pattern_direction: PatternDirection::ParallelToLength,
        price: 130,
    };

    let cut_piece_a = CutPiece {
        quantity: 6,
        external_id: Some(1),
        length: 814,
        width: 465,
        can_rotate: false,
        pattern_direction: PatternDirection::ParallelToLength,
    };

    let mut optimizer = Optimizer::new();
    optimizer.add_stock_piece(plywood);
    optimizer.add_cut_piece(cut_piece_a);
    optimizer.set_cut_width(2);
    optimizer.set_random_seed(1);

    let result = optimizer.optimize_guillotine(|_| {});

    assert!(result.is_ok());
    if let Ok(solution) = result {
        assert_eq!(solution.stock_pieces.len(), 2);
        sanity_check_solution(&solution, 6);
    }
}

#[test]
fn deterministic_solutions() {
    // Run the same optimization multiple times with the same random seed and
    // check if the solution is the same each time.
    let solutions: Vec<Solution> = (0..10)
        .map(|_| {
            let plywood = StockPiece {
                quantity: Some(2),
                length: 2440,
                width: 1220,
                pattern_direction: PatternDirection::ParallelToLength,
                price: 130,
            };

            let cut_piece_a = CutPiece {
                quantity: 6,
                external_id: Some(1),
                length: 814,
                width: 465,
                can_rotate: false,
                pattern_direction: PatternDirection::ParallelToLength,
            };

            let mut optimizer = Optimizer::new();
            optimizer.add_stock_piece(plywood);
            optimizer.add_cut_piece(cut_piece_a);
            optimizer.set_cut_width(2);
            optimizer.set_random_seed(1);

            optimizer.optimize_guillotine(|_| {}).unwrap()
        })
        .collect();

    solutions.windows(2).for_each(|window| {
        let solution1 = &window[0];
        let solution2 = &window[1];
        assert_eq!(solution1.fitness, solution2.fitness);
        assert_eq!(solution1.price, solution2.price);
        solution1
            .stock_pieces
            .iter()
            .zip(solution2.stock_pieces.iter())
            .for_each(|(stock_piece1, stock_piece2)| {
                assert_eq!(stock_piece1.width, stock_piece2.width);
                assert_eq!(stock_piece1.length, stock_piece2.length);
                assert_eq!(
                    stock_piece1.pattern_direction,
                    stock_piece2.pattern_direction
                );
                assert_eq!(stock_piece1.price, stock_piece2.price);
                stock_piece1
                    .cut_pieces
                    .iter()
                    .zip(stock_piece2.cut_pieces.iter())
                    .for_each(|(cut_piece1, cut_piece2)| {
                        assert_eq!(cut_piece1, cut_piece2);
                    });
            })
    });
}

#[test]
fn guillotine_top_k_returns_ranked_candidates() {
    let top = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_pieces(CUT_PIECES.iter().cloned().collect::<Vec<_>>())
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine_top_k(3, |_| {})
        .unwrap();

    assert!(!top.solutions.is_empty());
    assert!(top.solutions.len() <= 3);
    for solution in &top.solutions {
        sanity_check_solution(solution, CUT_PIECES.len());
    }
}

#[test]
fn guillotine_top_k_first_matches_best_solution() {
    let best = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_pieces(CUT_PIECES.iter().cloned().collect::<Vec<_>>())
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine(|_| {})
        .unwrap();

    let top = Optimizer::new()
        .add_stock_pieces(STOCK_PIECES.iter().cloned().collect::<Vec<_>>())
        .add_cut_pieces(CUT_PIECES.iter().cloned().collect::<Vec<_>>())
        .set_cut_width(1)
        .set_random_seed(1)
        .optimize_guillotine_top_k(5, |_| {})
        .unwrap();

    assert!(!top.solutions.is_empty());
    let first = &top.solutions[0];
    assert_eq!(best.fitness, first.fitness);
    assert_eq!(best.price, first.price);
    assert_eq!(best.stock_pieces.len(), first.stock_pieces.len());
    assert_eq!(
        best.stock_pieces
            .iter()
            .map(|s| s.cut_pieces.len())
            .sum::<usize>(),
        first
            .stock_pieces
            .iter()
            .map(|s| s.cut_pieces.len())
            .sum::<usize>()
    );
}

// Reference the original two complete passes, including a trial clone for
// *every* existing bin on best-fit. In particular, opening a new bin uses the
// random stream even when the heuristic of this pass is deterministic.
fn reference_constructions<B: Bin + Send + Clone + Into<ResultStockPiece>>(
    optimizer: &Optimizer,
) -> Vec<Solution> {
    let mut result = Vec::new();
    let mut cuts: Vec<_> = optimizer.cut_pieces.iter().collect();
    cuts.sort_by_key(|c| std::cmp::Reverse(c.width * c.length));
    for best_fit in [false, true] {
        for rule in B::possible_heuristics() {
            let mut rng = rand::rngs::StdRng::seed_from_u64(optimizer.random_seed);
            let mut unit = OptimizerUnit::<B> {
                bins: Vec::new(),
                possible_stock_pieces: &optimizer.stock_pieces,
                available_stock_pieces: optimizer.stock_pieces.clone(),
                unused_cut_pieces: Default::default(),
                blade_width: optimizer.cut_width,
            };
            for &cut in &cuts {
                let placed = if best_fit {
                    let mut best = None;
                    for (i, bin) in unit.bins.iter().enumerate() {
                        let mut trial = bin.clone();
                        if trial.insert_cut_piece_with_heuristic(cut, &rule) {
                            let fitness = trial.fitness();
                            if best.is_none_or(|(_, old)| fitness > old) {
                                best = Some((i, fitness));
                            }
                        }
                    }
                    match best {
                        Some((i, _)) => unit.bins[i].insert_cut_piece_with_heuristic(cut, &rule),
                        None => unit.add_to_new_bin(cut, &mut rng),
                    }
                } else {
                    unit.first_fit_with_heuristic(cut, &rule, &mut rng)
                };
                if !placed {
                    unit.unused_cut_pieces.insert(cut.clone());
                }
            }
            if unit.bins.is_empty() {
                continue;
            }
            let mut stock: Vec<ResultStockPiece> = unit.bins.drain(..).map(Into::into).collect();
            stock.sort_by_key(|s| std::cmp::Reverse((s.width, s.length)));
            let price = stock.iter().map(|s| s.price).sum();
            result.push(Solution::from_components(unit.fitness(), stock, price));
        }
    }
    result
}

fn same_layout(left: &Solution, right: &Solution) -> bool {
    left.fitness == right.fitness
        && left.price == right.price
        && left.stock_pieces.len() == right.stock_pieces.len()
        && left
            .stock_pieces
            .iter()
            .zip(&right.stock_pieces)
            .all(|(a, b)| {
                a.width == b.width
                    && a.length == b.length
                    && a.price == b.price
                    && a.pattern_direction == b.pattern_direction
                    && a.cut_pieces == b.cut_pieces
            })
}

fn check_constructions<B: Bin + Send + Clone + Into<ResultStockPiece>>(optimizer: &Optimizer) {
    let reference = reference_constructions::<B>(optimizer);
    let public = optimizer.construct::<B>(false);
    assert_eq!(public.len(), reference.len());
    let mut unique = Vec::<&Solution>::new();
    for (a, b) in reference.iter().zip(public.iter()) {
        assert!(same_layout(a, b));
        for (lhs, rhs) in a.stock_pieces.iter().zip(&b.stock_pieces) {
            let bounds = |r: &Rect| (r.x, r.y, r.width, r.length);
            assert!(lhs
                .waste_pieces
                .iter()
                .map(bounds)
                .eq(rhs.waste_pieces.iter().map(bounds)));
        }
        if !unique.iter().any(|other| same_layout(other, a)) {
            unique.push(a);
        }
    }
    let service = optimizer.construct::<B>(true);
    assert_eq!(unique.len(), service.len());
    for (a, b) in unique.iter().zip(&service) {
        assert!(same_layout(a, b));
        assert!(b.stock_pieces.iter().all(|s| s.waste_pieces.is_empty()));
    }
}

#[test]
fn placement_fast_path_preserves_both_assignment_policies_and_ties() {
    for seed in 0..10 {
        let mut opt = Optimizer::new();
        opt.set_random_seed(seed).set_cut_width((seed % 3) as usize);
        for (price, stock) in STOCK_PIECES.iter().enumerate() {
            let mut s = stock.clone();
            s.quantity = if seed % 3 == 0 { Some(1) } else { None };
            s.price = price;
            opt.add_stock_piece(s);
        }
        for i in 0..14 {
            opt.add_cut_piece(CutPiece {
                external_id: Some(i),
                width: 9 + (i * 13 + seed as usize * 7) % 42,
                length: 10 + (i * 7) % 66,
                quantity: if i % 4 == 0 { 3 } else { 1 },
                pattern_direction: PatternDirection::None,
                can_rotate: seed % 2 == 0 && i % 3 != 0,
            });
        }
        check_constructions::<GuillotineBin>(&opt);
        check_constructions::<MaxRectsBin>(&opt);
    }
}

#[test]
fn single_size_reuse_preserves_the_original_ga_top_k_boundary() {
    fn check<B: Bin + Clone + Send + Into<ResultStockPiece>>(opt: &Optimizer, k: usize) {
        let run = || {
            opt.optimize_with_stock_pieces_top_k::<B, _>(&opt.stock_pieces, k, &|_| {})
                .unwrap()
        };
        let mut original = run();
        original.extend(run());
        original.sort_by(solution_ordering_desc);
        original.truncate(k);

        let actual = opt
            .optimize_top_k::<B, _>(k, |p| assert!((0.0..=1.0).contains(&p)))
            .unwrap();
        assert_eq!(actual.solutions.len(), original.len());
        assert!(original
            .iter()
            .zip(&actual.solutions)
            .all(|(a, b)| same_layout(a, b)));
    }
    for k in [1, 3, 6, 12] {
        let mut opt = Optimizer::new();
        opt.add_stock_piece(STOCK_PIECES[0].clone())
            .add_cut_pieces(CUT_PIECES.iter().cloned())
            .set_random_seed(17 + k as u64)
            .set_ga_epochs(4)
            .set_cut_width(1);
        check::<MaxRectsBin>(&opt, k);
        check::<GuillotineBin>(&opt, k);
    }
}

#[test]
fn component_areas_include_singletons_and_transitive_kerf_contacts() {
    assert_eq!(free_rect_connected_components(&[], 3), (0, 0));
    let rects = (0..21)
        .map(|i| Rect {
            x: i % 7 * 12,
            y: i / 7 * 15,
            width: 10,
            length: 10,
        })
        .collect::<Vec<_>>();
    assert_eq!(free_rect_connected_components(&rects[..1], 0), (1, 100));
    assert_eq!(free_rect_connected_components(&rects, 1), (21, 100));
    assert_eq!(free_rect_connected_components(&rects, 2), (3, 700));
    assert_eq!(free_rect_connected_components(&rects, 5), (1, 2100));
}

#[test]
fn same_openings_produce_identical_single_stock_results() {
    for guillotine in [true, false] {
        for can_rotate in [true, false] {
            for sheets in [2, 3] {
                let mut seen = std::collections::HashMap::<_, Vec<Solution>>::new();
                let mut compared = 0;
                let mut stock = STOCK_PIECES[0].clone();
                stock.quantity = Some(sheets);
                let mut opt = Optimizer::new();
                opt.add_stock_piece(stock.clone()).set_cut_width(1);
                let mut cuts = Vec::new();
                for i in 0..14 {
                    cuts.push(CutPiece {
                        external_id: Some(i),
                        width: 9 + (i * 13) % 31,
                        length: 10 + (i * 7) % 46,
                        quantity: 1,
                        pattern_direction: PatternDirection::None,
                        can_rotate: can_rotate && i % 4 != 0,
                    });
                }
                opt.add_cut_pieces(cuts.iter().cloned());
                let first = cuts
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, p)| std::cmp::Reverse(p.width * p.length))
                    .unwrap()
                    .0;
                let openings = WindowOpenings::new(&[stock], &cuts, guillotine);
                assert!(openings.key(0, 9, first).is_none());
                for seed in 0..256 {
                    opt.set_random_seed(seed);
                    let key = openings.key(seed, sheets, first).unwrap();
                    let layouts = if guillotine {
                        opt.build_guillotine_placements()
                    } else {
                        opt.build_nested_placements()
                    };
                    if let Some(old) = seen.get(&key) {
                        assert_eq!(old.len(), layouts.len());
                        assert!(
                            old.iter().zip(&layouts).all(|(a, b)| same_layout(a, b)),
                            "seed {} produced a new layout for {:?}",
                            seed,
                            key
                        );
                        compared += 1;
                    } else {
                        seen.insert(key, layouts);
                    }
                }
                assert!(compared > 0);
            }
        }
    }
}

#[test]
fn window_stops_only_at_the_first_minimum_complete_fit() {
    for guillotine in [true, false] {
        for seed in 0..24 {
            let mut opt = Optimizer::new();
            let mut stock = STOCK_PIECES[0].clone();
            stock.quantity = Some(3);
            opt.set_random_seed(seed)
                .set_cut_width(1)
                .add_stock_piece(stock);
            for (i, p) in CUT_PIECES.iter().enumerate() {
                let mut piece = p.clone();
                piece.quantity = 1 + (i + seed as usize) % 4;
                opt.add_cut_piece(piece);
            }
            let full = if guillotine {
                opt.build_guillotine_placements()
            } else {
                opt.build_nested_placements()
            };
            let best = full
                .iter()
                .filter(|s| s.fitness >= 0.0)
                .min_by_key(|s| s.stock_pieces.len());
            let lower = best.map_or(1, |s| s.stock_pieces.len());
            for bound in [0, 1, lower] {
                let actual = opt.build_window_placement(guillotine, bound);
                match (best, actual) {
                    (Some(a), Some(b)) => assert!(same_layout(a, &b)),
                    (None, None) => {}
                    _ => panic!("a window changed feasibility"),
                }
            }
        }
    }
}

#[test]
fn bounded_window_matches_full_construction_across_shortages_and_equal_areas() {
    // Use fixed generated sizes, with deliberate ties, mixed rotation
    // rights and missing inventory. Compare individual placements.
    for guillotine in [true, false] {
        let mut complete = 0;
        let mut incomplete = 0;
        for seed in 0..96usize {
            let mut opt = Optimizer::new();
            let mut stock = STOCK_PIECES[0].clone();
            stock.quantity = Some(1 + seed % 5);
            opt.set_random_seed(seed as u64)
                .set_cut_width(seed % 3)
                .add_stock_piece(stock);
            for i in 0..(5 + seed % 9) {
                let (width, length) = match i % 5 {
                    0 => (30, 22),
                    1 => (22, 30),
                    _ => (9 + (17 * i + seed) % 29, 10 + (i * 7 + seed * 3) % 48),
                };
                opt.add_cut_piece(CutPiece {
                    external_id: Some(i),
                    width,
                    length,
                    quantity: 1 + usize::from(i % 4 == 0),
                    pattern_direction: PatternDirection::None,
                    can_rotate: seed % 4 != 3 && (i + seed) % 3 != 0,
                });
            }
            let full = if guillotine {
                opt.build_guillotine_placements()
            } else {
                opt.build_nested_placements()
            };
            let expected = full
                .iter()
                .filter(|s| s.fitness >= 0.0)
                .min_by_key(|s| s.stock_pieces.len());
            if expected.is_some() {
                complete += 1;
            } else {
                incomplete += 1;
            }
            for bound in [1, expected.map_or(1, |s| s.stock_pieces.len())] {
                match (expected, opt.build_window_placement(guillotine, bound)) {
                    (Some(a), Some(b)) => {
                        assert!(same_layout(a, &b), "winner changed for seed {}", seed)
                    }
                    (None, None) => {}
                    _ => panic!("feasibility changed for seed {}", seed),
                }
            }
        }
        assert!(complete > 0 && incomplete > 0);
    }
}

#[test]
fn fitness_bounds_preserve_winners_for_odd_gaps_mixed_sizes_and_custom_penalties() {
    for (gap, zone_penalty, fill_penalty) in [
        (0, 0.0, 0.0),
        (1, 0.7, 0.12),
        (3, 0.0, 0.6),
        (7, -0.5, 0.2),
        (4, 0.3, -0.7),
    ] {
        let mut opt = Optimizer::new();
        opt.set_random_seed(398).set_cut_width(gap);
        opt.add_stock_pieces(STOCK_PIECES.iter().cloned());
        for i in 0..28 {
            opt.add_cut_piece(CutPiece {
                external_id: Some(i),
                width: 7 + (i * 13 + gap * 3) % 42,
                length: 10 + (i * 11) % 66,
                quantity: 1 + usize::from(i % 5 == 0),
                pattern_direction: PatternDirection::None,
                can_rotate: i % 4 != 0,
            });
        }
        let config = GaFitnessConfig {
            zone_penalty,
            fill_penalty,
        };
        with_ga_fitness_config(config, || {
            check_constructions::<GuillotineBin>(&opt);
            check_constructions::<MaxRectsBin>(&opt);
        });
    }
}

#[test]
fn fitness_upper_bound_respects_first_bin_ties_and_arithmetic_limits() {
    fn check<B: Bin>() {
        let none = PatternDirection::None;
        let part = CutPieceWithId {
            id: 0,
            external_id: None,
            width: 10,
            length: 10,
            pattern_direction: none,
            can_rotate: false,
        };
        let bin = B::new(20, 20, 0, none, 0);
        let score = 0.25f64.powf(2.0);
        assert!(bin.can_fit(&part));
        assert!(bin.can_improve_fitness(&part, score.next_down()));
        assert!(!bin.can_improve_fitness(&part, score));
        let large = B::new(2_000_000_000, 2_000_000_000, 0, none, 0);
        assert!(large.can_improve_fitness(&part, 1.0));
        let config = GaFitnessConfig {
            zone_penalty: -0.1,
            fill_penalty: 0.2,
        };
        with_ga_fitness_config(config, || assert!(bin.can_improve_fitness(&part, 1.0)));
    }
    let config = GaFitnessConfig {
        zone_penalty: 0.5,
        fill_penalty: 0.0,
    };
    with_ga_fitness_config(config, || {
        check::<MaxRectsBin>();
        check::<GuillotineBin>();
    });
}

#[test]
fn cancelled_population_never_returns_a_partial_candidate() {
    let mut optimizer = Optimizer::new();
    let stop = Arc::new(AtomicBool::new(true));
    optimizer
        .add_stock_pieces(STOCK_PIECES.iter().cloned())
        .add_cut_pieces(CUT_PIECES.iter().take(6).cloned())
        .set_ga_epochs(10)
        .set_ga_cancellation(Arc::clone(&stop));
    assert!(matches!(
        optimizer.optimize_nested_top_k(2, |_| panic!("cancelled at start")),
        Err(Error::Cancelled)
    ));
    assert!(optimizer.build_window_placement(false, 1).is_none());
    assert!(optimizer.build_window_placement(true, 1).is_none());
    assert!(optimizer.build_nested_placements().is_empty());
    assert!(optimizer.build_guillotine_placements().is_empty());
    let later = Arc::new(AtomicBool::new(false));
    optimizer.set_ga_cancellation(Arc::clone(&later));
    let calls = std::cell::Cell::new(0);
    let result = optimizer.optimize_guillotine_top_k(2, |_| {
        calls.set(calls.get() + 1);
        later.store(true, Ordering::Relaxed);
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(calls.get(), 1);
    // A stopped attempt cannot affect another one, even on this thread.
    optimizer.set_ga_cancellation(Arc::new(AtomicBool::new(false)));
    assert!(optimizer.optimize_guillotine_top_k(2, |_| {}).is_ok());
    assert!(optimizer.optimize_nested_top_k(2, |_| {}).is_ok());
}

#[test]
fn placement_deduplication_preserves_order_for_repeated_external_ids_and_shortages() {
    for quantity in [Some(1), Some(2), None] {
        let mut stock = STOCK_PIECES[0].clone();
        stock.quantity = quantity;
        stock.price = 17;
        let mut opt = Optimizer::new();
        opt.add_stock_piece(stock)
            .set_random_seed(711)
            .set_cut_width(1);
        for (i, (width, length)) in [(22, 38), (17, 26), (35, 18), (22, 38), (29, 11)]
            .iter()
            .copied()
            .enumerate()
        {
            opt.add_cut_piece(CutPiece {
                quantity: 3,
                external_id: if i % 2 == 0 { None } else { Some(12) },
                width,
                length,
                pattern_direction: PatternDirection::None,
                can_rotate: i != 3,
            });
        }
        check_constructions::<GuillotineBin>(&opt);
        check_constructions::<MaxRectsBin>(&opt);
    }
}
