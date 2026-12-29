use super::*;
use crate::models::Trim;

fn at(x: f64, y: f64, w: f64, h: f64) -> Placement {
    Placement {
        item_id: "test".into(),
        instance: 1,
        x_mm: x,
        y_mm: y,
        width_mm: w,
        height_mm: h,
        rotated: false,
        pattern_direction: PatternDirection::None,
    }
}

#[test]
fn clearance_checks_interiors_even_without_kerf() {
    let a = at(0.0, 0.0, 100.0, 100.0);
    for other in [
        a.clone(),
        at(10.0, 20.0, 30.0, 40.0),
        at(99.9, 99.9, 50.0, 90.0),
    ] {
        assert!(!separated(&a, &other, 0.0));
    }
    assert!(separated(&a, &at(100.0, 0.0, 60.0, 20.0), 0.0));
    assert!(separated(&a, &at(103.0, 104.0, 60.0, 20.0), 5.0));
    assert!(!separated(&a, &at(103.0, 103.9, 60.0, 20.0), 5.0));
    assert!(!valid_load(&[a], 99.999, 100.0, 0.0));
}

#[test]
fn distinguish_pinwheels_from_full_cuts() {
    let pinwheel = [
        at(0.0, 0.0, 300.0, 200.0),
        at(300.0, 0.0, 200.0, 300.0),
        at(0.0, 200.0, 200.0, 300.0),
        at(200.0, 300.0, 300.0, 200.0),
    ];
    assert!(valid_load(&pinwheel, 500.0, 500.0, 0.0));
    assert!(!sliceable(&pinwheel, 0.0));
    let mut group = pinwheel.to_vec();
    group.push(at(500.0, 0.0, 200.0, 500.0));
    assert!(!sliceable(&group, 0.0));
    let grid = [
        at(0.0, 0.0, 200.0, 400.0),
        at(205.0, 0.0, 100.0, 200.0),
        at(205.0, 205.0, 100.0, 195.0),
    ];
    assert!(sliceable(&grid, 5.0));
    assert!(!sliceable(&grid, 5.001));
}

#[test]
fn slicing_frontier_respects_instance_counts_and_rotation_locks() {
    let board = Board {
        w: 100,
        h: 100,
        gap: 0,
    };
    let mut parts = vec![
        Part {
            w: 60,
            h: 40,
            rotate: false
        };
        2
    ];
    parts.extend(
        [Part {
            w: 40,
            h: 60,
            rotate: false,
        }; 2],
    );
    // The pinwheel is impossible with through cuts. Turning two parts
    // alone does not help until there is room for the second strip.
    let mut budget = 10000;
    let locked = slicing::solve(&parts, board, 128, &mut budget).unwrap();
    assert_eq!(locked.ends.len(), 2);
    assert!(locked.placed.iter().all(|p| !p.rotated));
    let larger = Board {
        w: 120,
        h: 90,
        ..board
    };
    for part in &mut parts[2..] {
        part.rotate = true;
    }
    let optimum = slicing::solve(&parts, larger, 128, &mut budget).unwrap();
    assert_eq!(optimum.ends, vec![4]);
    let mut ids = optimum.placed.iter().map(|p| p.id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, vec![0, 1, 2, 3]);
    assert_eq!(optimum.placed.iter().filter(|p| p.rotated).count(), 2);
    assert!(slicing::solve(&parts, larger, 4, &mut budget).is_none());
    assert!(slicing::solve(&parts, larger, 128, &mut 0).is_none());
}

#[test]
fn complete_repack_preserves_prefix_and_rejects_bad_geometry_or_precision() {
    let body = serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"nested","objective":"min_waste","kerf_mm":0.0,"spacing_mm":0.0,
            "trim_mm":{"left":0.0,"right":0.0,"top":0.0,"bottom":0.0}},
        "stock":[{"id":"a","width_mm":100.0,"height_mm":100.0,"qty":1},
                 {"id":"b","width_mm":100.0,"height_mm":100.0,"qty":2}],
        "items":[{"id":"test","width_mm":50.0,"height_mm":100.0,"qty":3,
            "rotation":"allow_90","pattern_direction":"along_height"}]
    });
    let mut req: OptimizeRequest = serde_json::from_value(body).unwrap();
    let mut layers = Vec::new();
    for (instance, (stock_id, index)) in [("a", 0), ("b", 0), ("b", 1)].into_iter().enumerate() {
        let p = Placement {
            instance: instance as u32 + 1,
            pattern_direction: PatternDirection::AlongHeight,
            ..at(0.0, 0.0, 50.0, 100.0)
        };
        layers.push(Solution {
            stock_id: stock_id.into(),
            index,
            width_mm: 100.0,
            height_mm: 100.0,
            trim_mm: Trim {
                left: 0.0,
                right: 0.0,
                top: 0.0,
                bottom: 0.0,
            },
            placements: vec![p],
        });
    }
    let out = improve(&req, &layers, None).expect("two halves fit together");
    assert_eq!(out.len(), 2);
    assert_eq!((&out[0].stock_id, out[0].index), (&layers[0].stock_id, 0));
    assert_eq!((&out[1].stock_id, out[1].index), (&layers[1].stock_id, 0));
    let mut instances = out
        .iter()
        .flat_map(|s| &s.placements)
        .map(|p| {
            assert!(!p.rotated);
            p.instance
        })
        .collect::<Vec<_>>();
    instances.sort_unstable();
    assert_eq!(instances, vec![1, 2, 3]);
    layers[2].placements[0].instance = 1;
    assert!(improve(&req, &layers, None).is_none());
    layers[2].placements[0].instance = 3;
    req.params.kerf_mm = 0.0004;
    assert!(improve(&req, &layers, None).is_none());
    req.params.kerf_mm = 0.0;
    // In a sheet request the initial solver already rounded this edge.
    // Vacuum and all clearance parameters keep the strict grid check.
    req.items[0].width_mm = 49.9995;
    let rounded = improve(&req, &layers, None).unwrap();
    assert_eq!(rounded.len(), 2);
    assert!(rounded
        .iter()
        .flat_map(|s| &s.placements)
        .all(|p| p.width_mm == 50.0));
    assert!(improve(&req, &layers, Some(VacuumDirection::Width)).is_none());
    req.items[0].width_mm = 49.9994;
    assert!(improve(&req, &layers, None).is_none());
    req.items[0].width_mm = 50.0;
    req.stock[1].height_mm = 150.0;
    assert!(improve(&req, &layers, None).is_none());
}

#[test]
fn slot_bound_counts_wide_parts_and_allows_legal_turns() {
    let board = Board {
        w: 100,
        h: 100,
        gap: 0,
    };
    // Area alone gives one. Every part exceeds half the board on
    // both axes. Single-axis slot counts give two, their product three.
    let locked = Part {
        w: 51,
        h: 60,
        rotate: false,
    };
    assert_eq!(sheet_bound(&[locked; 3], board, 3), 3);
    // Conversely four 51 x 46 parts do fit on a 100 x 100 sheet as a
    // pinwheel. They also tile 102 x 92 exactly or its transpose.
    let turn = Part {
        w: 51,
        h: 46,
        rotate: true,
    };
    for (w, h) in [(102, 92), (92, 102), (100, 100)] {
        assert_eq!(sheet_bound(&[turn; 4], Board { w, h, ..board }, 4), 1);
    }
    let must_turn = Board {
        w: 46,
        h: 102,
        ..board
    };
    assert_eq!(sheet_bound(&[turn; 2], must_turn, 2), 1);
}

#[test]
fn equal_sheet_tradeoffs_do_not_replace_valid_cut_patterns() {
    let valid = Goal::Sheet {
        slicing: true,
        protect_lead: false,
    };
    let old = Score {
        sheets: 2,
        bbox: 90,
        corner: 30,
        usable_corner: 24,
        largest: 18,
        min_used: 14,
        ..Score::default()
    };
    let compact = Score { bbox: 85, ..old };
    assert!(compact.eligible(old, &valid, false));
    assert!(!old.eligible(old, &valid, false));
    for worse in [
        Score {
            corner: 29,
            ..compact
        },
        Score {
            usable_corner: 23,
            ..compact
        },
        Score {
            largest: 17,
            ..compact
        },
        Score {
            min_used: 15,
            ..compact
        },
        Score {
            sheets: 3,
            ..compact
        },
    ] {
        assert!(!worse.eligible(old, &valid, false));
        assert_eq!(
            worse.eligible(old, &valid, true),
            worse.sheets == old.sheets
        );
    }
    let fixed = Goal::Feed { explicit: true };
    assert!(!compact.eligible(old, &fixed, false));
    assert!(Score { sheets: 1, ..old }.eligible(old, &fixed, false));
}

#[test]
fn repeated_batches_reuse_patterns_without_reusing_part_ids() {
    let req: OptimizeRequest = serde_json::from_str(include_str!(
        "../../tests/fixtures/multisheet_varied_4sheets.json"
    ))
    .unwrap();
    let gap = units(req.params.kerf_mm + req.params.spacing_mm).unwrap();
    let board = Board {
        w: 2_050_000 + gap,
        h: 2_780_000 + gap,
        gap,
    };
    let mut parts = Vec::new();
    for p in &req.items {
        let part = Part {
            w: units(p.width_mm).unwrap() + gap,
            h: units(p.height_mm).unwrap() + gap,
            rotate: p.rotation == Rotation::Allow90,
        };
        parts.extend(std::iter::repeat_n(part, 10 * p.qty as usize));
    }
    assert_eq!(parts.len(), 400);
    for short in [false, true] {
        let result = search::dense_sheets(&parts, board, false, 39, short).unwrap();
        assert!(result.ends.len() <= 39);
        let mut seen = vec![false; parts.len()];
        for layout in result.sheets() {
            for (i, p) in layout.iter().enumerate() {
                assert!(!std::mem::replace(&mut seen[p.id], true));
                let original = parts[p.id];
                let (w, h) = if p.rotated {
                    (original.h, original.w)
                } else {
                    (original.w, original.h)
                };
                assert_eq!((p.rect.width(), p.rect.height()), (w, h));
                assert!(p.rect.right <= board.w && p.rect.bottom <= board.h);
                assert!(layout[i + 1..]
                    .iter()
                    .all(|other| !p.rect.intersects(other.rect)));
            }
        }
        assert!(seen.into_iter().all(|used| used));
    }
}

#[test]
fn limited_stock_keeps_each_original_copy_when_only_some_can_be_recovered() {
    let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm","params":{"layout_mode":"nested","objective":"min_waste",
            "kerf_mm":5,"spacing_mm":0,"trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
        "stock":[{"id":"a","width_mm":100,"height_mm":100,"qty":1}],
        "items":[{"id":"test","width_mm":45,"height_mm":95,"qty":3,
            "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let base = Solution {
        stock_id: "a".into(),
        index: 0,
        width_mm: 100.0,
        height_mm: 100.0,
        trim_mm: req.params.trim_mm,
        placements: vec![Placement {
            instance: 2,
            ..at(0.0, 0.0, 45.0, 95.0)
        }],
    };
    for mode in [LayoutMode::Nested, LayoutMode::Guillotine] {
        req.params.layout_mode = Some(mode);
        let mut missing = [1, 3]
            .map(|instance| UnplacedItem {
                item_id: "test".into(),
                instance,
                width_mm: 45.0,
                height_mm: 95.0,
                reason: "qty_limit".into(),
            })
            .into_iter()
            .collect::<Vec<_>>();
        let recovered = finish(&req, std::slice::from_ref(&base), None, &missing).unwrap();
        assert_eq!(recovered.len(), 1);
        assert!(valid_sheet(
            &recovered[0],
            5.0,
            mode == LayoutMode::Guillotine
        ));
        remove_recovered(&mut missing, &recovered);
        let mut ids = recovered[0]
            .placements
            .iter()
            .map(|p| p.instance)
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&2));
        assert_eq!(missing.len(), 1);
        ids.push(missing[0].instance);
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);
    }
}

#[test]
fn contour_search_keeps_orientation_and_distinguishes_cut_models() {
    let parts = vec![
        Part {
            w: 60,
            h: 40,
            rotate: false,
        },
        Part {
            w: 60,
            h: 40,
            rotate: false,
        },
        Part {
            w: 40,
            h: 60,
            rotate: false,
        },
        Part {
            w: 40,
            h: 60,
            rotate: false,
        },
    ];
    let mut problem = Problem {
        goal: Goal::Sheet {
            slicing: false,
            protect_lead: false,
        },
        board: Board {
            w: 100,
            h: 100,
            gap: 0,
        },
        transpose: false,
        parts,
        source: Vec::new(),
    };
    // These dimensions can form a pinwheel. It is not a cutting tree.
    let wheel = skyline::find(&problem, 1, CutQuality::Max, skyline::Purpose::Reduce).unwrap();
    assert_eq!(wheel.ends, [4]);
    problem.goal = Goal::Sheet {
        slicing: true,
        protect_lead: false,
    };
    assert!(skyline::find(&problem, 1, CutQuality::Max, skyline::Purpose::Reduce).is_none());
    problem.board.w = 120;
    let grid = skyline::find(&problem, 1, CutQuality::Max, skyline::Purpose::Reduce).unwrap();
    assert_eq!(grid.ends, [4]);
    assert!(grid.placed.iter().all(|p| !p.rotated));
    let mut ids = grid.placed.iter().map(|p| p.id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, [0, 1, 2, 3]);
    for (i, p) in grid.placed.iter().enumerate() {
        assert!(grid.placed[i + 1..]
            .iter()
            .all(|q| !p.rect.intersects(q.rect)));
    }
    problem.parts.resize(65, problem.parts[0]);
    assert!(skyline::find(&problem, 10, CutQuality::Max, skyline::Purpose::Reduce).is_none());
}

#[test]
fn moving_positions_exposes_a_corner_without_turning_the_parts() {
    let board = Board {
        w: 102,
        h: 102,
        gap: 2,
    };
    let mut l = Layout {
        placed: [0, 80]
            .into_iter()
            .enumerate()
            .map(|(id, start)| Placed {
                id,
                rotated: false,
                rect: Rect {
                    x: start,
                    y: start,
                    right: start + 22,
                    bottom: start + 22,
                },
            })
            .collect(),
        ends: vec![2],
    };
    let corner = |layout: &Layout| {
        board.corner(&mut layout.placed.iter().map(|p| p.rect).collect::<Vec<_>>())
    };
    assert_eq!(corner(&l), (0, 0));
    assert!(l.align_offcuts(board));
    assert_eq!(corner(&l), (80 * 80, 78 * 78));
    assert!(l
        .placed
        .iter()
        .all(|p| !p.rotated && p.rect.width() == 22 && p.rect.height() == 22));
    assert!(!l.align_offcuts(board));
}

#[test]
fn film_target_can_trade_two_partitions_for_one_fewer_mark() {
    // All items use the table width. Pairing long + short twice crosses
    // both marks on both loads. Pairing long + long frees a shorter load.
    let board = Board {
        w: 1_080_000,
        h: 2_870_000,
        gap: 80_000,
    };
    let trim = Trim {
        left: 0.,
        right: 0.,
        top: 10.,
        bottom: 0.,
    };
    let parts = [1_280_000, 1_280_000, 730_000, 710_000]
        .map(|h| Part {
            w: board.w,
            h,
            rotate: false,
        })
        .to_vec();
    let mut problem = Problem {
        board,
        goal: Goal::Film {
            meter: FilmMeter::new(1000., 2800., trim),
            along_x: false,
        },
        transpose: false,
        parts,
        source: Vec::new(),
    };
    let mut old = Layout::default();
    for pair in [[0, 2], [1, 3]] {
        let mut y = 0;
        for id in pair {
            let bottom = y + problem.parts[id].h;
            old.placed.push(Placed {
                id,
                rotated: false,
                rect: Rect {
                    x: 0,
                    y,
                    right: board.w,
                    bottom,
                },
            });
            y = bottom;
        }
        old.ends.push(old.placed.len());
    }
    for along_x in [false, true] {
        if along_x {
            let Goal::Film { along_x, .. } = &mut problem.goal else {
                unreachable!()
            };
            *along_x = true;
            std::mem::swap(&mut problem.board.w, &mut problem.board.h);
            for p in &mut problem.parts {
                std::mem::swap(&mut p.w, &mut p.h);
            }
            for p in &mut old.placed {
                std::mem::swap(&mut p.rect.x, &mut p.rect.y);
                std::mem::swap(&mut p.rect.right, &mut p.rect.bottom);
            }
        }
        let shorter = search::target_marks(&problem, &old).unwrap();
        let a = Score::measure(&problem, &old, &mut Vec::new());
        let b = Score::measure(&problem, &shorter, &mut Vec::new());
        assert_eq!((a.marks, b.marks), (4, 3));
        assert_eq!((a.sheets, a.feed), (b.sheets, b.feed));
        assert_eq!(shorter.placed.len(), 4);
        assert!(shorter.placed.iter().all(|p| !p.rotated));
    }
}

#[test]
fn transformed_bounds_preserve_known_mixed_orientation_splits() {
    // All four rectangles tile one sheet for every choice of the cuts.
    // The second and third are supplied turned, so the bound must use
    // the cheaper legal orientation separately for every part.
    let board = Board {
        w: 23,
        h: 17,
        gap: 1,
    };
    for x in 2..22 {
        for y in 2..16 {
            let z = 17 - y;
            let parts = [
                Part {
                    w: x,
                    h: y,
                    rotate: false,
                },
                Part {
                    w: z,
                    h: x,
                    rotate: true,
                },
                Part {
                    w: z,
                    h: 23 - x,
                    rotate: true,
                },
                Part {
                    w: 23 - x,
                    h: y,
                    rotate: false,
                },
            ];
            assert_eq!(sheet_bound(&parts, board, 2), 1, "x={x}, y={y}");
        }
    }
}

#[test]
fn many_parts_on_one_sheet_reconstruct_every_slicing_block() {
    // All full-width strips have to be stacked. Several of the strips
    // are specified across the grain and need a legal quarter-turn.
    let board = Board {
        w: 160,
        h: 80,
        gap: 1,
    };
    let mut parts = vec![
        Part {
            w: 160,
            h: 5,
            rotate: false
        };
        16
    ];
    for i in [3, 7, 9] {
        parts[i] = Part {
            w: 5,
            h: 160,
            rotate: true,
        };
    }
    let mut layout = slicing::blocks(&parts, board, 1).unwrap();
    assert_eq!(layout.ends, vec![16]);
    layout.placed.sort_by_key(|p| p.rect.y);
    for (i, p) in layout.placed.iter().enumerate() {
        assert_eq!(
            (p.rect.x, p.rect.y, p.rect.right, p.rect.bottom),
            (0, i as u32 * 5, 160, i as u32 * 5 + 5)
        );
        assert_eq!(p.rotated, parts[p.id].rotate);
    }
    let mut ids = layout.placed.iter().map(|p| p.id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, (0..16).collect::<Vec<_>>());
    parts[9].rotate = false;
    assert!(slicing::blocks(&parts, board, 1).is_none());
}

#[test]
fn mixed_sizes_preserve_material_and_index_prefix_for_interleaved_sheets() {
    let req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"nested","objective":"min_waste","kerf_mm":0,"spacing_mm":0,
            "trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
        "stock":[{"id":"a","width_mm":100,"height_mm":100,"qty":2},
                 {"id":"b","width_mm":100,"height_mm":125,"qty":2}],
        "items":[{"id":"test","width_mm":50,"height_mm":100,"qty":4,
            "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let layers = (0..4)
        .map(|i| {
            let stock = &req.stock[i % 2];
            Solution {
                stock_id: stock.id.clone(),
                index: (i / 2) as u32,
                width_mm: stock.width_mm,
                height_mm: stock.height_mm,
                trim_mm: req.params.trim_mm,
                placements: vec![Placement {
                    instance: i as u32 + 1,
                    ..at(0.0, 0.0, 50.0, 100.0)
                }],
            }
        })
        .collect::<Vec<_>>();
    let result = improve(&req, &layers, None).unwrap();
    assert_eq!(result.len(), 2);
    for (i, s) in result.iter().enumerate() {
        assert_eq!(s.stock_id, req.stock[i].id);
        assert_eq!(s.index, 0);
        let mut copies = s.placements.iter().map(|p| p.instance).collect::<Vec<_>>();
        copies.sort_unstable();
        assert_eq!(copies, [i as u32 + 1, i as u32 + 3]);
        assert!(valid_sheet(s, 0.0, false));
    }
}

#[test]
fn large_guillotine_job_keeps_all_copies_when_windows_save_sheets() {
    let req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"guillotine","objective":"min_sheets","kerf_mm":0,
             "spacing_mm":0,"trim_mm":{"left":0,"right":0,"top":0,"bottom":0},
             "engine":"heuristic","cut_quality":"fast"},
        "stock":[{"id":"sheet","width_mm":600,"height_mm":600,"qty":129}],
        "items":[{"id":"test","width_mm":300,"height_mm":200,"qty":516,
            "rotation":"allow_90","pattern_direction":"none"}]
    }))
    .unwrap();
    let layers = (0..129u32)
        .map(|index| {
            let mut placements = vec![
                at(0.0, 0.0, 300.0, 200.0),
                at(300.0, 0.0, 200.0, 300.0),
                at(0.0, 200.0, 200.0, 300.0),
                at(200.0, 300.0, 300.0, 200.0),
            ];
            for (i, p) in placements.iter_mut().enumerate() {
                p.instance = index * 4 + i as u32 + 1;
                p.rotated = p.width_mm == 200.0;
            }
            Solution {
                stock_id: "sheet".into(),
                index,
                width_mm: 600.0,
                height_mm: 600.0,
                trim_mm: req.params.trim_mm,
                placements,
            }
        })
        .collect::<Vec<_>>();
    let result = improve(&req, &layers, None).unwrap();
    assert!(result.len() < layers.len());
    let mut ids = Vec::new();
    for (i, s) in result.iter().enumerate() {
        assert_eq!(s.index, i as u32);
        assert!(valid_sheet(s, 0.0, true));
        ids.extend(s.placements.iter().map(|p| p.instance));
    }
    ids.sort_unstable();
    assert_eq!(ids, (1..=516).collect::<Vec<_>>());
}

#[test]
fn one_piece_can_leave_a_wider_offcut_only_if_it_may_turn() {
    let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"nested","objective":"min_waste","kerf_mm":2.0,"spacing_mm":0.0,
            "trim_mm":{"left":0.0,"right":0.0,"top":0.0,"bottom":0.0}},
        "stock":[{"id":"s","width_mm":180.0,"height_mm":100.0,"qty":1}],
        "items":[{"id":"test","width_mm":70.0,"height_mm":40.0,"qty":1,
            "rotation":"allow_90","pattern_direction":"none"}]
    }))
    .unwrap();
    let mut before = [Solution {
        stock_id: "s".into(),
        index: 0,
        width_mm: 180.0,
        height_mm: 100.0,
        trim_mm: req.params.trim_mm,
        placements: vec![at(0.0, 0.0, 70.0, 40.0)],
    }];
    let after = improve(&req, &before, None).unwrap();
    let p = &after[0].placements[0];
    assert!(p.rotated);
    assert_eq!((p.width_mm, p.height_mm), (40.0, 70.0));
    assert!(improve(&req, &after, None).is_none());
    req.items[0].pattern_direction = PatternDirection::AlongHeight;
    before[0].placements[0].pattern_direction = PatternDirection::AlongHeight;
    assert!(improve(&req, &before, None).is_none());
}

#[test]
fn compact_a_sheet_without_changing_copies_or_an_explicit_feed_plan() {
    let mut problem = Problem {
        goal: Goal::Feed { explicit: true },
        board: Board {
            w: 102,
            h: 102,
            gap: 2,
        },
        parts: vec![
            Part {
                w: 22,
                h: 22,
                rotate: false
            };
            3
        ],
        transpose: false,
        source: vec![],
    };
    let mut row = Layout {
        placed: [0, 40, 80]
            .into_iter()
            .enumerate()
            .map(|(id, x)| Placed {
                id,
                rect: Rect {
                    x,
                    y: 0,
                    right: x + 22,
                    bottom: 22,
                },
                rotated: false,
            })
            .collect(),
        ends: vec![3],
    };
    let original = Score::measure(&problem, &row, &mut Vec::new());
    assert!(!row.compact_sheet(&problem));
    assert_eq!(row.placed[2].rect.x, 80);
    problem.goal = Goal::Sheet {
        slicing: true,
        protect_lead: false,
    };
    assert!(row.compact_sheet(&problem));
    let after = Score::measure(&problem, &row, &mut Vec::new());
    assert!(after.bbox < original.bbox);
    assert!(after.corner >= original.corner && after.usable_corner >= original.usable_corner);
    assert_eq!(after.bbox, 64 * 20);
    for (i, p) in row.placed.iter().enumerate() {
        assert_eq!(i, p.id);
        assert!(!p.rotated);
        assert!(row.placed[..i].iter().all(|q| !q.rect.intersects(p.rect)));
    }
}

#[test]
fn contour_inventory_handles_both_halves_of_the_mask() {
    let mut problem = Problem {
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        board: Board {
            w: 80,
            h: 80,
            gap: 0,
        },
        parts: vec![
            Part {
                w: 10,
                h: 10,
                rotate: false
            };
            128
        ],
        source: Vec::new(),
        transpose: false,
    };
    let grid = skyline::find(&problem, 2, CutQuality::Fast, skyline::Purpose::Reduce).unwrap();
    assert_eq!(grid.ends, [64, 128]);
    let mut ids = grid.placed.iter().map(|p| p.id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, (0..128).collect::<Vec<_>>());
    for sheet in grid.sheets() {
        for (i, p) in sheet.iter().enumerate() {
            assert!(p.rect.right <= 80 && p.rect.bottom <= 80);
            assert!(sheet[..i].iter().all(|q| !q.rect.intersects(p.rect)));
        }
    }
    problem.parts.push(problem.parts[0]);
    assert!(skyline::find(&problem, 3, CutQuality::Max, skyline::Purpose::Reduce).is_none());
}

#[test]
fn tight_pair_recovers_each_copy_and_two_full_cut_trees() {
    // All coordinates include one outgoing clearance. A complete block
    // uses twelve of the copies and leaves a second exact tiling.
    let board = Board {
        w: 100,
        h: 120,
        gap: 2,
    };
    let mut parts = vec![
        Part {
            w: 50,
            h: 20,
            rotate: false
        };
        24
    ];
    let layout = slicing::blocks(&parts, board, 2).unwrap();
    assert_eq!(layout.ends, [12, 24]);
    let mut seen = [false; 24];
    for sheet in layout.sheets() {
        let mut cuts = Vec::new();
        for p in sheet {
            assert!(!std::mem::replace(&mut seen[p.id], true));
            assert!(!p.rotated);
            let r = p.rect;
            assert_eq!((r.width(), r.height()), (50, 20));
            assert!(r.right <= board.w && r.bottom <= board.h);
            cuts.push(at(r.x as f64, r.y as f64, 48.0, 18.0));
        }
        assert!(valid_load(&cuts, 98.0, 118.0, 2.0));
        assert!(sliceable(&cuts, 2.0));
    }
    assert!(seen.into_iter().all(|v| v));
    parts[0].w += 1;
    assert!(slicing::blocks(&parts, board, 2).is_none());
}

#[test]
fn a_larger_corner_does_not_justify_splitting_an_existing_offcut() {
    let board = Board {
        w: 1_000_000,
        h: 1_000_000,
        gap: 0,
    };
    let problem = Problem {
        board,
        parts: vec![
            Part {
                w: 200_000,
                h: 600_000,
                rotate: false,
            },
            Part {
                w: 400_000,
                h: 400_000,
                rotate: false,
            },
        ],
        goal: Goal::Sheet {
            slicing: false,
            protect_lead: false,
        },
        source: Vec::new(),
        transpose: false,
    };
    let arrange = |coords: [(u32, u32); 2]| Layout {
        ends: vec![2],
        placed: coords
            .into_iter()
            .enumerate()
            .map(|(id, (x, y))| {
                let part = problem.parts[id];
                Placed {
                    id,
                    rotated: false,
                    rect: Rect {
                        x,
                        y,
                        right: x + part.w,
                        bottom: y + part.h,
                    },
                }
            })
            .collect(),
    };
    let old = arrange([(0, 100_000), (600_000, 200_000)]);
    let divided = arrange([(400_000, 400_000), (200_000, 0)]);
    let compact = arrange([(0, 0), (200_000, 0)]);
    let initial = Score::measure(&problem, &old, &mut Vec::new());
    let trial = Score::measure(&problem, &divided, &mut Vec::new());
    assert!(trial.eligible(initial, &problem.goal, false));
    assert!(trial.corner > initial.corner && trial.bbox < initial.bbox);
    let baseline = OnceCell::new();
    assert!(!problem.protect_offcuts(&old, &divided, &baseline));
    assert!(problem.protect_offcuts(&old, &compact, &baseline));
    assert_eq!(problem.fragmentation(&old).zones, 1);
    assert_eq!(problem.fragmentation(&divided).zones, 2);
}

#[test]
fn one_sheet_frontier_respects_the_budget_and_reconstructs_each_copy() {
    let problem = Problem {
        board: Board {
            w: 120,
            h: 200,
            gap: 0,
        },
        parts: vec![
            Part {
                w: 60,
                h: 30,
                rotate: true
            };
            3
        ],
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        source: Vec::new(),
        transpose: false,
    };
    let mut layout = Layout {
        ends: vec![3],
        placed: (0..3)
            .map(|id| {
                let y = 30 * id as u32;
                Placed {
                    id,
                    rotated: false,
                    rect: Rect {
                        x: 0,
                        y,
                        right: 60,
                        bottom: y + 30,
                    },
                }
            })
            .collect(),
    };
    let old = Score::measure(&problem, &layout, &mut Vec::new());
    assert!(!slicing::polish(&problem, &mut layout, &mut 0));
    assert!(slicing::polish(&problem, &mut layout, &mut 1_000));
    let after = Score::measure(&problem, &layout, &mut Vec::new());
    assert!(after.corner > old.corner && after.bbox <= old.bbox);
    assert!(layout.placed.iter().any(|p| p.rotated));
    let mut ids = layout.placed.iter().map(|p| p.id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, [0, 1, 2]);
}

#[test]
fn dense_pattern_cover_obeys_counts_rotations_clearance_and_cut_mode() {
    // All lengths include an outgoing clearance of two. Two tall
    // parts leave a strip for two turned parts on each of six sheets.
    let mut problem = Problem {
        board: Board {
            w: 100,
            h: 120,
            gap: 2,
        },
        parts: (0..12)
            .flat_map(|_| {
                [
                    Part {
                        w: 50,
                        h: 80,
                        rotate: false,
                    },
                    Part {
                        w: 40,
                        h: 50,
                        rotate: true,
                    },
                ]
            })
            .collect(),
        goal: Goal::Sheet {
            slicing: false,
            protect_lead: false,
        },
        source: Vec::new(),
        transpose: false,
    };
    for _ in 0..2 {
        let plan = skyline::cover(&problem, 6).unwrap();
        assert_eq!(plan.ends.len(), 6);
        let mut used = [false; 24];
        for sheet in plan.sheets() {
            let mut cuts = Vec::new();
            for p in sheet {
                assert!(!std::mem::replace(&mut used[p.id], true));
                let part = problem.parts[p.id];
                assert_eq!(p.rotated, part.rotate);
                let dims = if p.rotated {
                    (part.h, part.w)
                } else {
                    (part.w, part.h)
                };
                let r = p.rect;
                assert_eq!((r.width(), r.height()), dims);
                cuts.push(at(
                    r.x as f64,
                    r.y as f64,
                    (r.width() - 2) as f64,
                    (r.height() - 2) as f64,
                ));
            }
            assert!(valid_load(
                &cuts,
                (problem.board.w - 2) as f64,
                (problem.board.h - 2) as f64,
                2.0
            ));
        }
        assert!(used.into_iter().all(|v| v));
        std::mem::swap(&mut problem.board.w, &mut problem.board.h);
        for p in &mut problem.parts {
            std::mem::swap(&mut p.w, &mut p.h);
        }
    }
    assert!(skyline::cover(&problem, 5).is_none());
    problem.goal = Goal::Sheet {
        slicing: true,
        protect_lead: false,
    };
    assert!(skyline::cover(&problem, 6).is_none());
    problem.goal = Goal::Sheet {
        slicing: false,
        protect_lead: false,
    };
    for p in &mut problem.parts {
        p.rotate = false;
    }
    assert!(skyline::cover(&problem, 6).is_none());
}

#[test]
fn ordered_slicing_uses_a_bounded_table_and_keeps_each_locked_instance() {
    // All thirteen sizes differ. A full table would need 8,192 entries.
    let problem = Problem {
        board: Board {
            w: 200,
            h: 400,
            gap: 2,
        },
        parts: (8..=20)
            .map(|w| Part {
                w,
                h: 20,
                rotate: false,
            })
            .collect(),
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        source: Vec::new(),
        transpose: false,
    };
    let mut layout = Layout {
        ends: vec![13],
        placed: problem
            .parts
            .iter()
            .enumerate()
            .rev()
            .map(|(id, p)| {
                let y = 25 * id as u32;
                Placed {
                    id,
                    rotated: false,
                    rect: Rect {
                        x: 0,
                        y,
                        right: p.w,
                        bottom: y + p.h,
                    },
                }
            })
            .collect(),
    };
    let old = Score::measure(&problem, &layout, &mut Vec::new());
    let mut budget = 1;
    assert!(!slicing::polish(&problem, &mut layout, &mut budget));
    assert_eq!(budget, 0);
    assert!(slicing::polish(&problem, &mut layout, &mut 320_000));
    let after = Score::measure(&problem, &layout, &mut Vec::new());
    assert!(after.bbox < old.bbox && after.corner >= old.corner);
    layout.placed.sort_by_key(|p| p.id);
    assert_eq!(layout.placed.len(), problem.parts.len());
    for (id, p) in layout.placed.iter().enumerate() {
        assert_eq!(p.id, id);
        assert!(!p.rotated);
        assert_eq!((p.rect.width(), p.rect.height()), (problem.parts[id].w, 20));
        assert!(p.rect.right <= problem.board.w && p.rect.bottom <= problem.board.h);
    }
    assert!(geometry::through_cuts(
        &mut layout.placed,
        &|p, horizontal| {
            let r = p.rect;
            if horizontal {
                (r.y, r.bottom)
            } else {
                (r.x, r.right)
            }
        }
    ));
}

#[test]
fn varied_high_volume_runs_can_fill_a_sheet_from_one_kind() {
    // Twelve strip heights, all divisors of the padded sheet length.
    // The full-sheet patterns require 8 to 50 copies per kind.
    let board = Board {
        w: 72,
        h: 1200,
        gap: 2,
    };
    let mut parts = Vec::new();
    for h in [24, 25, 30, 40, 48, 50, 60, 75, 80, 100, 120, 150] {
        let p = Part {
            w: board.w,
            h,
            rotate: false,
        };
        parts.extend(std::iter::repeat_n(p, (board.h / h) as usize));
    }
    for slicing in [false, true] {
        let layout = search::dense_sheets(&parts, board, slicing, 12, true).unwrap();
        assert_eq!(layout.ends.len(), 12);
        let mut seen = vec![false; parts.len()];
        for sheet in layout.sheets() {
            let mut bottom = 0;
            for p in sheet {
                assert!(!std::mem::replace(&mut seen[p.id], true));
                assert!(!p.rotated);
                assert_eq!((p.rect.x, p.rect.right), (0, board.w));
                assert_eq!(p.rect.height(), parts[p.id].h);
                assert_eq!(p.rect.y, bottom);
                bottom = p.rect.bottom;
            }
            assert_eq!(bottom, board.h);
        }
        assert!(seen.into_iter().all(|v| v));
    }
}

fn mixed_pair(height: u32, left: u32, right: u32) -> (OptimizeRequest, Vec<Solution>) {
    let req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"guillotine","objective":"min_waste","kerf_mm":0,"spacing_mm":0,
                  "trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
        "stock":[{"id":"s","width_mm":1000,"height_mm":height,"qty":2}],
        "items":[{"id":"a","width_mm":600,"height_mm":left,"qty":2,
                  "rotation":"forbid","pattern_direction":"none"},
                 {"id":"b","width_mm":400,"height_mm":right,"qty":2,
                  "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let sheets = (0..2)
        .map(|index| Solution {
            stock_id: "s".into(),
            index,
            width_mm: 1000.0,
            height_mm: height.into(),
            trim_mm: req.params.trim_mm,
            placements: vec![
                Placement {
                    item_id: "a".into(),
                    instance: index + 1,
                    ..at(0.0, 0.0, 600.0, left.into())
                },
                Placement {
                    item_id: "b".into(),
                    instance: index + 1,
                    ..at(600.0, 0.0, 400.0, right.into())
                },
            ],
        })
        .collect();
    (req, sheets)
}

#[test]
fn exchanging_pieces_decreases_the_envelope_without_fragmenting_the_offcut() {
    let (req, sheets) = mixed_pair(1000, 500, 600);
    let revised = slicing::polish_pairs(&req, &sheets, None).unwrap();
    assert_eq!(revised.len(), 2);
    assert!(revised.iter().all(|s| valid_sheet(s, 0.0, true)));
    let (p, before) = Problem::read(&req, &sheets, None, &[]).unwrap();
    let (_, after) = Problem::read(&req, &revised, None, &[]).unwrap();
    let score = |l: &Layout| Score::measure(&p, l, &mut Vec::new());
    let (a, b) = (score(&before), score(&after));
    assert!(b.keeps_offcuts(a));
    assert!(p.protect_offcuts(&before, &after, &OnceCell::new()));
    assert_eq!((a.bbox, b.bbox), (1_200_000_000_000, 1_080_000_000_000));
    assert_eq!((a.min_used, b.min_used), (540_000_000_000, 480_000_000_000));
    assert!(slicing::polish_pairs(&req, &revised, None).is_none());
}

#[test]
fn two_film_loads_cross_one_less_mark_in_either_row_direction() {
    let (mut req, sheets) = mixed_pair(2800, 850, 2000);
    req.params.layout_mode = Some(LayoutMode::VacuumTable);
    for direction in [VacuumDirection::Width, VacuumDirection::Height] {
        let axis = Some(direction);
        req.params.vacuum = Some(crate::models::VacuumParams {
            direction: axis,
            algorithm: Some(VacuumAlgorithm::MinFilm),
        });
        let result = slicing::polish_pairs(&req, &sheets, axis).unwrap();
        assert_eq!(result.len(), 2);
        let score = |s: &[Solution]| {
            let (problem, l) = Problem::read(&req, s, axis, &[]).unwrap();
            assert_eq!(l.placed.len(), 4);
            Score::measure(&problem, &l, &mut Vec::new())
        };
        let (a, b) = (score(&sheets), score(&result));
        assert_eq!((a.marks, b.marks), (4, 3));
        assert_eq!((a.feed, b.feed), (4_000_000, 3_700_000));
    }
}

#[test]
fn removing_a_middle_sheet_preserves_the_stock_prefix_and_all_instances() {
    let (mut req, mut sheets) = mixed_pair(1000, 1000, 500);
    req.items[0].qty = 1;
    let mut last = req.items[0].clone();
    last.id = "full".into();
    last.width_mm = 1000.0;
    req.items.push(last);
    let mut extra = req.stock[0].clone();
    extra.qty = Some(1);
    extra.id = "first".into();
    req.stock.insert(0, extra);
    sheets[0].stock_id = "first".into();
    sheets[0].placements = vec![Placement {
        item_id: "a".into(),
        ..at(0.0, 0.0, 600.0, 1000.0)
    }];
    sheets[1].index = 0;
    sheets[1].placements = (1..=2)
        .map(|instance| Placement {
            item_id: "b".into(),
            instance,
            ..at(0.0, 500.0 * f64::from(instance - 1), 400.0, 500.0)
        })
        .collect();
    sheets.push(Solution {
        index: 1,
        placements: vec![Placement {
            item_id: "full".into(),
            ..at(0.0, 0.0, 1000.0, 1000.0)
        }],
        ..sheets[1].clone()
    });
    let revised = slicing::polish_pairs(&req, &sheets, None).unwrap();
    assert_eq!(revised.len(), 2);
    assert_eq!((&*revised[0].stock_id, revised[0].index), ("first", 0));
    assert_eq!((&*revised[1].stock_id, revised[1].index), ("s", 0));
    assert_eq!(revised[1].placements[0].item_id, "full");
    let (_, l) = Problem::read(&req, &revised, None, &[]).unwrap();
    assert_eq!(l.placed.len(), 4);
}

#[test]
fn round_clearance_can_save_a_sheet_while_a_full_cut_still_needs_two() {
    // At opposite corners the physical gaps are 60 and 80 mm.
    // The pair is exactly 100 mm apart. A through cut needs 100 mm
    // along one axis and cannot use this arrangement.
    let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"nested","objective":"min_sheets","kerf_mm":90,"spacing_mm":10,
                  "engine":"heuristic","cut_quality":"fast",
                  "trim_mm":{"left":10,"right":10,"top":10,"bottom":10}},
        "stock":[{"id":"s","width_mm":1020,"height_mm":1520,"qty":2}],
        "items":[{"id":"a","width_mm":470,"height_mm":810,"qty":1,
                  "rotation":"forbid","pattern_direction":"none"},
                 {"id":"b","width_mm":470,"height_mm":610,"qty":1,
                  "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let mut sheets = req
        .items
        .iter()
        .enumerate()
        .map(|(i, p)| Solution {
            stock_id: "s".into(),
            index: i as u32,
            width_mm: 1020.0,
            height_mm: 1520.0,
            trim_mm: req.params.trim_mm,
            placements: vec![Placement {
                item_id: p.id.clone(),
                ..at(0.0, 0.0, p.width_mm, p.height_mm)
            }],
        })
        .collect::<Vec<_>>();
    let (problem, _) = Problem::read(&req, &sheets, None, &[]).unwrap();
    assert_eq!(sheet_bound(&problem.parts, problem.board, 2), 2);
    for axis in [
        None,
        Some(VacuumDirection::Width),
        Some(VacuumDirection::Height),
    ] {
        req.params.layout_mode = Some(if axis.is_some() {
            LayoutMode::VacuumTable
        } else {
            LayoutMode::Nested
        });
        let result = improve(&req, &sheets, axis).unwrap();
        assert_eq!(result.len(), 1);
        assert!(valid_sheet(&result[0], 100.0, false));
        assert!(!valid_sheet(&result[0], 100.0, true));
        assert_eq!(result[0].placements.len(), 2);
        let a = &result[0].placements[0];
        let b = &result[0].placements[1];
        assert!(!a.rotated && !b.rotated);
        // Reflection within the occupied rectangle can change the
        // corner used for each ID. The required distances stay exact.
        let dx = (a.x_mm - b.x_mm - b.width_mm).max(b.x_mm - a.x_mm - a.width_mm);
        let dy = (a.y_mm - b.y_mm - b.height_mm).max(b.y_mm - a.y_mm - a.height_mm);
        assert_eq!((dx, dy), (60.0, 80.0));
    }
    req.params.layout_mode = Some(LayoutMode::Guillotine);
    assert!(improve(&req, &sheets, None).is_none_or(|s| s.len() == 2));
    req.params.layout_mode = Some(LayoutMode::Nested);
    req.stock[0].qty = Some(1);
    let mut missing = vec![UnplacedItem {
        item_id: "b".into(),
        instance: 1,
        width_mm: 470.0,
        height_mm: 610.0,
        reason: "qty_limit".into(),
    }];
    let result = finish(&req, &sheets[..1], None, &missing).unwrap();
    assert_eq!(result[0].placements.len(), 2);
    remove_recovered(&mut missing, &result);
    assert!(missing.is_empty());

    req.stock[0].qty = Some(2);
    req.stock[0].height_mm -= 0.001;
    for s in &mut sheets {
        s.height_mm = req.stock[0].height_mm;
    }
    assert!(improve(&req, &sheets, None).is_none_or(|s| s.len() == 2));
}

#[test]
fn a_diagonal_gap_can_avoid_the_second_film_mark() {
    // At full clearance in a column this load ends at 1810 mm.
    // Using both dimensions of the clearance gives 1790 mm.
    let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"vacuum_table","objective":"min_sheets","kerf_mm":100,
                  "spacing_mm":0,"vacuum":{"algorithm":"min_film"},
                  "trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
        "stock":[{"id":"s","width_mm":1000,"height_mm":2800,"qty":1}],
        "items":[{"id":"a","width_mm":470,"height_mm":1090,"qty":1,
                  "rotation":"forbid","pattern_direction":"none"},
                 {"id":"b","width_mm":470,"height_mm":620,"qty":1,
                  "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let sheets = [Solution {
        stock_id: "s".into(),
        index: 0,
        width_mm: 1000.0,
        height_mm: 2800.0,
        trim_mm: req.params.trim_mm,
        placements: vec![
            Placement {
                item_id: "a".into(),
                ..at(0.0, 0.0, 470.0, 1090.0)
            },
            Placement {
                item_id: "b".into(),
                ..at(0.0, 1190.0, 470.0, 620.0)
            },
        ],
    }];
    for axis in [VacuumDirection::Width, VacuumDirection::Height] {
        req.params.vacuum.as_mut().unwrap().direction = Some(axis);
        let (p, old) = Problem::read(&req, &sheets, Some(axis), &[]).unwrap();
        let new = rounded::shorten(&p, &old).unwrap();
        let a = Score::measure(&p, &old, &mut Vec::new());
        let b = Score::measure(&p, &new, &mut Vec::new());
        assert_eq!((a.marks, a.feed), (2, 1_810_000));
        assert_eq!((b.marks, b.feed), (1, 1_790_000));
        let out = p.emit(&new, &sheets, &old).unwrap();
        assert_eq!(out.len(), 1);
        assert!(valid_sheet(&out[0], 100.0, false));
    }
}

#[test]
fn assigning_blocks_to_either_sheet_keeps_every_instance_and_turn() {
    // All lengths in this fixture are half-millimetres. Three parts
    // have a locked orientation, and one long strip cannot turn to fit.
    let board = Board {
        w: 2100,
        h: 5600,
        gap: 0,
    };
    let parts = [
        (1944, 756, false),
        (1050, 1431, true),
        (521, 966, true),
        (487, 2128, false),
        (1904, 2042, true),
        (1037, 1436, true),
        (1440, 1221, true),
        (602, 1790, true),
        (1005, 2144, false),
        (517, 5577, true),
        (1398, 1720, true),
        (977, 1525, true),
    ]
    .map(|(w, h, rotate)| Part { w, h, rotate });
    assert_eq!(sheet_bound(&parts, board, 3), 2);
    let out = slicing::two(&parts, board, false).unwrap();
    check_partition(&parts, board, &out, 2);
}

#[test]
fn keeping_more_small_blocks_can_recover_a_dense_pair() {
    // Two near-equal width columns and a 7.5 mm gap. Prematurely
    // committing the larger joins prevents the two trees from closing.
    let board = Board {
        w: 2435,
        h: 4895,
        gap: 15,
    };
    let mut parts = [
        (1200, 2435),
        (1200, 2430),
        (2405, 1205),
        (1200, 1215),
        (595, 2435),
        (1205, 1215),
        (2405, 1205),
        (1205, 1205),
        (1200, 1210),
        (1205, 1210),
        (595, 2435),
        (1205, 1210),
    ]
    .map(|(w, h)| Part {
        w: w + board.gap,
        h: h + board.gap,
        rotate: false,
    });
    let out = slicing::two(&parts, board, true).unwrap();
    check_partition(&parts, board, &out, 2);
    parts[0].w = board.w + 1;
    assert!(slicing::two(&parts, board, true).is_none());
    assert!(slicing::two(&parts[..5], board, false).is_none());
}

fn check_partition(parts: &[Part], board: Board, out: &Layout, sheets: usize) {
    check_layout(parts, board, out, sheets, true);
}

fn check_layout(parts: &[Part], board: Board, out: &Layout, sheets: usize, slicing: bool) {
    assert_eq!(out.ends.len(), sheets);
    assert_eq!(out.placed.len(), parts.len());
    let mut seen = vec![false; parts.len()];
    let gap = board.gap;
    for sheet in out.sheets() {
        assert!(!sheet.is_empty());
        let mut cuts = Vec::new();
        for p in sheet {
            let part = parts[p.id];
            assert!(!std::mem::replace(&mut seen[p.id], true));
            assert!(!p.rotated || part.rotate);
            let r = p.rect;
            let dims = if p.rotated {
                (part.h, part.w)
            } else {
                (part.w, part.h)
            };
            assert_eq!(dims, (r.width(), r.height()));
            cuts.push(at(
                r.x as f64,
                r.y as f64,
                (r.width() - gap) as f64,
                (r.height() - gap) as f64,
            ));
        }
        assert!(valid_load(
            &cuts,
            (board.w - gap) as f64,
            (board.h - gap) as f64,
            gap as f64
        ));
        if slicing {
            assert!(sliceable(&cuts, gap as f64));
        }
    }
    assert!(seen.into_iter().all(|v| v));
}

#[test]
fn automatic_feed_only_trades_a_corridor_for_a_larger_saved_strip() {
    // All lengths are in microns. A 20 mm extra gap between the
    // 500 mm sides costs exactly 10 mm of the metre-wide roll.
    let mut problem = Problem {
        board: Board {
            w: 1_020_000,
            h: 1_520_000,
            gap: 20_000,
        },
        parts: vec![
            Part {
                w: 220_000,
                h: 520_000,
                rotate: false
            };
            2
        ],
        goal: Goal::Feed { explicit: false },
        source: Vec::new(),
        transpose: false,
    };
    let arrange = |extra: u32, top: u32| Layout {
        ends: vec![2],
        placed: [0, 220_000 + extra]
            .into_iter()
            .enumerate()
            .map(|(id, x)| Placed {
                id,
                rotated: false,
                rect: Rect {
                    x,
                    y: top,
                    right: x + 220_000,
                    bottom: top + 520_000,
                },
            })
            .collect(),
    };
    let old = arrange(0, 100_000);
    let exact = arrange(20_000, 90_000);
    let baseline = OnceCell::new();
    assert_eq!(problem.fragmentation(&old).corridors, 0);
    assert_eq!(problem.fragmentation(&exact).corridors, 10_000_000_000);
    assert!(!problem.protect_offcuts(&old, &arrange(1, 100_000), &baseline));
    assert!(!problem.protect_offcuts(&old, &arrange(20_000, 90_001), &baseline));
    assert!(problem.protect_offcuts(&old, &exact, &baseline));
    problem.goal = Goal::Sheet {
        slicing: false,
        protect_lead: false,
    };
    assert!(!problem.protect_offcuts(&old, &exact, &OnceCell::new()));
}

#[test]
fn repair_a_single_sheet_larger_than_a_search_window() {
    // A pinwheel and a strip of small squares fit together. A wider
    // first shelf frees the strip without crossing any part.
    let req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"guillotine","objective":"min_sheets","kerf_mm":0,
            "spacing_mm":0,"trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
        "stock":[{"id":"s","width_mm":600,"height_mm":600,"qty":1}],
        "items":[{"id":"test","width_mm":300,"height_mm":200,"qty":4,
            "rotation":"allow_90","pattern_direction":"none"},
            {"id":"small","width_mm":10,"height_mm":10,"qty":509,
            "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let mut placements = vec![
        at(0.0, 0.0, 300.0, 200.0),
        at(300.0, 0.0, 200.0, 300.0),
        at(0.0, 200.0, 200.0, 300.0),
        at(200.0, 300.0, 300.0, 200.0),
    ];
    for (i, p) in placements.iter_mut().enumerate() {
        p.rotated = p.width_mm == 200.0;
        p.instance = i as u32 + 1;
    }
    placements.extend((0..509).map(|i| Placement {
        item_id: "small".into(),
        instance: i + 1,
        ..at(
            (i % 60) as f64 * 10.0,
            500.0 + (i / 60) as f64 * 10.0,
            10.0,
            10.0,
        )
    }));
    let prior = [Solution {
        stock_id: "s".into(),
        index: 0,
        width_mm: 600.0,
        height_mm: 600.0,
        trim_mm: req.params.trim_mm,
        placements,
    }];
    assert!(valid_sheet(&prior[0], 0.0, false));
    assert!(!valid_sheet(&prior[0], 0.0, true));
    assert!(Problem::read(&req, &prior, None, &[]).is_none());
    let after = improve(&req, &prior, None).unwrap();
    assert_eq!(after.len(), 1);
    assert!(valid_sheet(&after[0], 0.0, true));
    let ids = |s: &Solution| {
        let mut list = s
            .placements
            .iter()
            .map(|p| (p.item_id.clone(), p.instance))
            .collect::<Vec<_>>();
        list.sort_unstable();
        list
    };
    assert_eq!(ids(&after[0]), ids(&prior[0]));
    assert!(improve(&req, &after, None).is_none());
}

#[test]
fn full_area_search_fills_the_pinwheel_only_for_nested() {
    let mut problem = Problem {
        goal: Goal::Sheet {
            slicing: false,
            protect_lead: false,
        },
        board: Board {
            w: 100,
            h: 100,
            gap: 1,
        },
        transpose: false,
        parts: [(60, 40), (40, 60), (60, 40), (40, 60), (20, 20)]
            .map(|(w, h)| Part {
                w,
                h,
                rotate: false,
            })
            .to_vec(),
        source: Vec::new(),
    };
    let wheel = skyline::tile(&problem, 1, CutQuality::Fast).unwrap();
    assert_eq!(wheel.ends, [5]);
    assert!(wheel.placed.iter().all(|p| !p.rotated));
    let rects = wheel
        .placed
        .iter()
        .map(|p| {
            let r = p.rect;
            at(
                r.x as f64,
                r.y as f64,
                (r.width() - 1) as f64,
                (r.height() - 1) as f64,
            )
        })
        .collect::<Vec<_>>();
    assert!(valid_load(&rects, 99.0, 99.0, 1.0));
    assert!(!sliceable(&rects, 1.0));
    problem.goal = Goal::Sheet {
        slicing: true,
        protect_lead: false,
    };
    assert!(skyline::tile(&problem, 1, CutQuality::Max).is_none());
    problem.parts[4].h -= 1;
    assert!(skyline::tile(&problem, 1, CutQuality::Max).is_none());
}

#[test]
fn full_area_search_reuses_each_copy_once_across_both_sheets() {
    let mut problem = Problem {
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        board: Board {
            w: 112,
            h: 176,
            gap: 3,
        },
        transpose: false,
        parts: vec![
            Part {
                w: 22,
                h: 14,
                rotate: true
            };
            128
        ],
        source: Vec::new(),
    };
    let complete = skyline::tile(&problem, 2, CutQuality::Fast).unwrap();
    check_partition(&problem.parts, problem.board, &complete, 2);
    assert!(complete.placed.iter().all(|p| p.rotated));
    problem.parts[0].rotate = false;
    assert!(skyline::tile(&problem, 2, CutQuality::Balanced).is_none());
    problem.parts.push(problem.parts[0]);
    assert!(skyline::tile(&problem, 2, CutQuality::Fast).is_none());
}

#[test]
fn moving_complete_rows_frees_a_larger_corner_in_either_table_direction() {
    for flip in [false, true] {
        let dims = |w: f64, h: f64| if flip { (h, w) } else { (w, h) };
        let axis = if flip {
            VacuumDirection::Height
        } else {
            VacuumDirection::Width
        };
        let (w1, h1) = dims(200., 300.);
        let (w2, h2) = dims(500., 200.);
        let req:OptimizeRequest=serde_json::from_value(serde_json::json!({
            "units":"mm",
            "params":{"layout_mode":"vacuum_table","objective":"min_waste","kerf_mm":5.0,
                      "spacing_mm":5.0,"vacuum":{"direction":if flip {"height"} else {"width"}},
                      "trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
            "stock":[{"id":"table","width_mm":800,"height_mm":800,"qty":1}],
            "items":[{"id":"test","width_mm":w1,"height_mm":h1,"qty":1,"rotation":"forbid","pattern_direction":"none"},
                     {"id":"wide","width_mm":w2,"height_mm":h2,"qty":1,"rotation":"forbid","pattern_direction":"none"}]
        })).unwrap();
        let (x, y) = dims(0., 310.);
        let original = vec![Solution {
            stock_id: "table".into(),
            index: 0,
            width_mm: 800.,
            height_mm: 800.,
            trim_mm: req.params.trim_mm,
            placements: vec![
                at(0., 0., w1, h1),
                Placement {
                    item_id: "wide".into(),
                    ..at(x, y, w2, h2)
                },
            ],
        }];
        let new = improve(&req, &original, Some(axis)).expect("whole rows can be reversed");
        assert_eq!(new.len(), 1);
        assert!(new[0].placements.iter().all(|p| !p.rotated));
        assert!(valid_sheet(&new[0], 10., true));
        let measure = |sheets: &[Solution]| {
            let (problem, l) = Problem::read(&req, sheets, Some(axis), &[]).unwrap();
            Score::measure(&problem, &l, &mut Vec::new())
        };
        let (old, new) = (measure(&original), measure(&new));
        assert_eq!(old.feed, new.feed);
        assert_eq!(old.bbox, new.bbox);
        assert_eq!(new.corner, area(600_000, 600_000));
        assert_eq!(new.usable_corner, area(590_000, 590_000));
        assert!(new.corner > old.corner);
    }
}

#[test]
fn different_first_cuts_can_improve_both_the_corner_and_the_envelope() {
    let row = [
        (0, 0, 260, 300),
        (0, 300, 280, 260),
        (260, 0, 190, 90),
        (0, 560, 190, 90),
    ];
    let problem = Problem {
        board: Board {
            w: 500,
            h: 700,
            gap: 0,
        },
        parts: row
            .iter()
            .enumerate()
            .map(|(i, &(_, _, w, h))| Part {
                w,
                h,
                rotate: i == 0,
            })
            .collect(),
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        source: Vec::new(),
        transpose: false,
    };
    let old = Layout {
        placed: row
            .into_iter()
            .enumerate()
            .map(|(id, (x, y, w, h))| Placed {
                id,
                rect: Rect {
                    x,
                    y,
                    right: x + w,
                    bottom: y + h,
                },
                rotated: false,
            })
            .collect(),
        ends: vec![4],
    };
    assert!(slicing::first_cut(&problem, &old, &mut 0, &mut 8192).is_none());
    assert!(slicing::first_cut(&problem, &old, &mut 10000, &mut 0).is_none());
    let new = slicing::first_cut(&problem, &old, &mut 10000, &mut 8192).unwrap();
    let score = |l| Score::measure(&problem, l, &mut Vec::new());
    assert!(score(&new).bbox < score(&old).bbox);
    assert!(score(&new).corner > score(&old).corner);
    assert!(reinsert::shared(&new.placed, 0) >= reinsert::shared(&old.placed, 0));
    check_partition(&problem.parts, problem.board, &new, 1);
}

#[test]
fn unchanged_film_charge_and_length_protect_against_extra_internal_space() {
    let board = Board {
        w: 1_000_000,
        h: 2_800_000,
        gap: 0,
    };
    let trim = Trim {
        left: 0.,
        right: 0.,
        top: 0.,
        bottom: 0.,
    };
    let mut problem = Problem {
        goal: Goal::Film {
            meter: FilmMeter::new(1000., 2800., trim),
            along_x: false,
        },
        transpose: false,
        source: Vec::new(),
        parts: vec![
            Part {
                w: 200_000,
                h: 900_000,
                rotate: false
            };
            2
        ],
        board,
    };
    let layout = |space: u32, top: u32| Layout {
        ends: vec![2],
        placed: [0, 200_000 + space]
            .into_iter()
            .enumerate()
            .map(|(id, x)| Placed {
                id,
                rotated: false,
                rect: Rect {
                    x,
                    y: top,
                    right: x + 200_000,
                    bottom: top + 900_000,
                },
            })
            .collect(),
    };
    let mut compact = layout(0, 0);
    let mut loose = layout(100_000, 0);
    let mut longer = layout(0, 100_000);
    for transposed in [false, true] {
        if transposed {
            problem.board = Board {
                w: board.h,
                h: board.w,
                ..board
            };
            problem.transpose = true;
            for p in &mut problem.parts {
                std::mem::swap(&mut p.w, &mut p.h);
            }
            let Goal::Film { along_x, .. } = &mut problem.goal else {
                unreachable!()
            };
            *along_x = true;
            for l in [&mut compact, &mut loose, &mut longer] {
                for p in &mut l.placed {
                    std::mem::swap(&mut p.rect.x, &mut p.rect.y);
                    std::mem::swap(&mut p.rect.right, &mut p.rect.bottom);
                }
            }
        }
        assert!(!problem.protect_offcuts(&compact, &loose, &OnceCell::new()));
        assert!(problem.protect_offcuts(&loose, &compact, &OnceCell::new()));
        assert!(problem.protect_offcuts(&longer, &loose, &OnceCell::new()));
    }
}

#[test]
fn narrow_strips_can_be_grouped_with_different_neighbors_on_two_sheets() {
    // All lengths include an 80 mm gap, in half millimetres.
    let board = Board {
        w: 2580,
        h: 5040,
        gap: 160,
    };
    let parts = [
        (769, 1317),
        (1279, 1255),
        (538, 2501),
        (1256, 1209),
        (1184, 1488),
        (1289, 1009),
        (1500, 634),
        (1291, 1253),
        (2488, 660),
        (660, 2486),
        (537, 2510),
        (1494, 1249),
        (1077, 1248),
        (1246, 1289),
        (650, 1481),
        (1277, 1257),
        (1260, 1274),
        (1320, 727),
    ]
    .map(|(w, h)| Part { w, h, rotate: true });
    let out = slicing::two(&parts, board, false).unwrap();
    check_partition(&parts, board, &out, 2);
}

#[test]
fn contact_search_closes_narrow_spaces_between_locked_parts() {
    // A fixed sequence can strand long strips on the third sheet.
    let board = Board {
        w: 2430,
        h: 4890,
        gap: 10,
    };
    let problem = Problem {
        board,
        goal: Goal::Sheet {
            slicing: false,
            protect_lead: false,
        },
        transpose: false,
        source: Vec::new(),
        parts: [
            (664, 2233),
            (400, 4862),
            (610, 1922),
            (1045, 1758),
            (557, 3434),
            (1054, 1971),
            (553, 1857),
            (1072, 885),
            (636, 1093),
            (1250, 1746),
            (602, 3179),
            (699, 1185),
            (1131, 918),
            (1150, 1310),
        ]
        .map(|(w, h)| Part {
            w,
            h,
            rotate: false,
        })
        .to_vec(),
    };
    let out = search::joint::find(&problem, 2).unwrap();
    check_layout(&problem.parts, board, &out, 2, false);
}

#[test]
fn joint_saw_search_preserves_full_cuts_and_turn_restrictions() {
    // Both the stock and the locked dimensions are in half millimetres.
    let board = Board {
        w: 2420,
        h: 4880,
        gap: 0,
    };
    let mut problem = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        transpose: false,
        source: Vec::new(),
        parts: [
            (1144, 577),
            (1136, 581),
            (1175, 561),
            (1095, 602),
            (570, 1168),
            (593, 1101),
            (1149, 1148),
            (610, 544),
            (1185, 556),
            (1131, 584),
            (1115, 1182),
            (545, 1199),
            (306, 2211),
            (271, 2411),
            (553, 1201),
            (1146, 576),
            (1179, 559),
            (1084, 1214),
            (1198, 1099),
            (1210, 544),
            (552, 1184),
            (1154, 572),
            (1206, 546),
            (540, 2420),
            (1197, 550),
            (1167, 565),
            (569, 585),
            (1193, 552),
        ]
        .map(|(w, h)| Part {
            w,
            h,
            rotate: false,
        })
        .to_vec(),
    };
    let out = search::joint::find(&problem, 2).unwrap();
    check_partition(&problem.parts, board, &out, 2);
    problem.parts[0].w = board.w + 1;
    assert!(search::joint::find(&problem, 2).is_none());
}

#[test]
fn comparing_all_open_sheets_reuses_slots_across_cut_trees() {
    // All lengths include a 35 mm clearance, in half millimetres.
    let board = Board {
        w: 2170,
        h: 5670,
        gap: 70,
    };
    let mut problem = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        transpose: false,
        source: Vec::new(),
        parts: [
            (350, 989),
            (912, 665),
            (923, 791),
            (678, 999),
            (405, 2100),
            (600, 643),
            (585, 359),
            (984, 289),
            (584, 1289),
            (937, 943),
            (633, 1074),
            (1247, 709),
            (1012, 971),
            (1051, 861),
            (887, 997),
            (699, 997),
            (310, 534),
            (473, 928),
            (1088, 276),
            (570, 880),
            (1490, 717),
            (575, 162),
            (699, 697),
            (879, 1471),
            (793, 789),
            (636, 986),
            (828, 1080),
            (441, 1132),
            (469, 1557),
            (730, 700),
            (959, 993),
            (544, 217),
            (826, 998),
            (904, 1425),
        ]
        .map(|(w, h)| Part { w, h, rotate: true })
        .to_vec(),
    };
    let out = search::across::find(&problem, 2).unwrap();
    check_partition(&problem.parts, board, &out, 2);
    problem.goal = Goal::Sheet {
        slicing: false,
        protect_lead: false,
    };
    let out = search::across::find(&problem, 3).unwrap();
    check_layout(&problem.parts, board, &out, out.ends.len(), false);
    assert!(out.ends.len() <= 3);
}

#[test]
fn similar_edges_with_rotation_locks_can_recover_a_dense_cut_tree() {
    // Recursively split a 2050 x 2780 mm sheet and slightly shrink its
    // parts. The original joints no longer line up exactly. Sizes here
    // include one 6.5 mm allowance and use half-millimetre units.
    let board = Board {
        w: 4113,
        h: 5573,
        gap: 13,
    };
    let parts = [
        (2294, 552, true),
        (1319, 1251, true),
        (1553, 879, true),
        (1490, 1126, true),
        (1023, 957, true),
        (1143, 1442, true),
        (745, 1138, true),
        (2292, 489, true),
        (880, 1104, true),
        (749, 2300, false),
        (1405, 882, true),
        (1434, 1061, true),
        (1220, 1438, false),
        (561, 1315, false),
        (1140, 679, false),
        (2304, 1028, false),
        (826, 1028, false),
    ]
    .map(|(w, h, rotate)| Part { w, h, rotate });
    for slicing in [false, true] {
        let job = slicing::DenseSheet::new(&parts, board, slicing, false, true).unwrap();
        let out = job.search(true).or_else(|| job.search(false)).unwrap();
        check_partition(&parts, board, &out, 1);
        assert!(out.placed.iter().any(|p| p.rotated));
        // Repair has the same search available only after the cheaper passes.
        let repair = slicing::DenseSheet::new(&parts, board, slicing, true, false).unwrap();
        assert!(repair.search(true).is_none());
        check_partition(&parts, board, &repair.search(false).unwrap(), 1);
    }
    let dense = |pieces: &[Part], stock| {
        slicing::DenseSheet::new(pieces, stock, true, true, true).is_some()
    };
    assert!(!dense(&parts[..9], board));
    assert!(!dense(&parts, Board { w: 3000, ..board }));
    assert!(!dense(&parts, Board { h: 8400, ..board }));
    assert!(!dense(
        &[Part {
            w: 600,
            h: 1000,
            rotate: true
        }; 33],
        board
    ));
}

#[test]
fn a_common_neighbor_must_stay_available_for_the_long_strips() {
    let board = Board {
        w: 2110,
        h: 5610,
        gap: 10,
    };
    let parts = [
        (5599, 198),
        (1029, 1046),
        (1682, 1050),
        (1397, 317),
        (289, 2770),
        (376, 5599),
        (1043, 1896),
        (5539, 150),
        (320, 1383),
        (5552, 299),
        (5565, 299),
        (1673, 1050),
        (288, 2792),
        (5533, 320),
        (1035, 900),
        (2784, 724),
        (5600, 168),
        (1053, 1201),
    ]
    .map(|(w, h)| Part { w, h, rotate: true });
    let out = slicing::two(&parts, board, false).unwrap();
    check_partition(&parts, board, &out, 2);
}

#[test]
fn repeated_parts_fit_in_the_single_sheet_quantity_table() {
    let board = Board {
        w: 4112,
        h: 5574,
        gap: 13,
    };
    let parts = [
        (1202, 3192),
        (792, 4152),
        (792, 4152),
        (702, 3312),
        (702, 3312),
        (1062, 1206),
        (1062, 1206),
        (1062, 1206),
        (806, 892),
        (212, 2412),
        (412, 1132),
        (572, 812),
        (572, 812),
    ]
    .map(|(w, h)| Part { w, h, rotate: true });
    let job = slicing::DenseSheet::new(&parts, board, true, true, true).unwrap();
    check_partition(&parts, board, &job.search(true).unwrap(), 1);
}

#[test]
fn a_tight_pair_fits_in_either_feed_direction() {
    // Two independent split trees, shuffled and rotated. No preference
    // about the feeding axis should force a third load.
    let mut job = Problem {
        goal: Goal::Feed { explicit: true },
        board: Board {
            w: 2490,
            h: 4950,
            gap: 70,
        },
        parts: [
            (1233, 1000),
            (1215, 530),
            (1255, 526),
            (3542, 578),
            (2420, 922),
            (1240, 1740),
            (1744, 1227),
            (770, 1253),
            (654, 3569),
            (1712, 1259),
            (993, 1233),
            (1237, 1785),
            (832, 2420),
            (1775, 1243),
        ]
        .into_iter()
        .map(|(w, h)| Part { w, h, rotate: true })
        .collect(),
        transpose: false,
        source: Vec::new(),
    };
    for _ in 0..2 {
        let plan = skyline::find(&job, 2, CutQuality::Fast, skyline::Purpose::Reduce).unwrap();
        check_layout(&job.parts, job.board, &plan, 2, false);
        std::mem::swap(&mut job.board.w, &mut job.board.h);
        for part in &mut job.parts {
            std::mem::swap(&mut part.w, &mut part.h);
        }
        job.transpose = !job.transpose;
    }
}

#[test]
fn envelope_limit_counts_physical_area_only_when_saving_a_sheet_is_impossible() {
    // Each 50 × 50 part needs its own 100 × 100 sheet with a 10 unit gap.
    let board = Board {
        w: 110,
        h: 110,
        gap: 10,
    };
    let parts = [Part {
        w: 60,
        h: 60,
        rotate: false,
    }; 3];
    for slicing in [false, true] {
        let fits = |limit, area| {
            let mut search = search::Search::new(parts.len(), 100_000);
            search.max_bbox = Some(area);
            let mut layout = Layout::default();
            let found = search.construct(&parts, board, 0, slicing, limit, &mut layout);
            if found {
                check_layout(&parts, board, &layout, 3, slicing);
            }
            found
        };
        assert!(fits(3, 7_500));
        assert!(!fits(3, 7_499));
        assert!(fits(4, 1));
    }
}

#[test]
fn an_irreducible_cycle_uses_only_available_spare_stock() {
    // In padded coordinates the five parts tile a 100 × 100 square.
    // Either first cut would leave a strip whose area cannot be made
    // from areas 2400 and 400 with just one copy of the centre.
    let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"guillotine","objective":"min_waste",
            "engine":"heuristic","cut_quality":"fast","kerf_mm":1.0,"spacing_mm":1.0,
            "trim_mm":{"left":1,"right":1,"top":1,"bottom":1}},
        "stock":[{"id":"first","width_mm":100.0,"height_mm":100.0,"qty":1}],
        "items":[
            {"id":"a","width_mm":58,"height_mm":38,"qty":2,"rotation":"forbid","pattern_direction":"none"},
            {"id":"b","width_mm":38,"height_mm":58,"qty":2,"rotation":"forbid","pattern_direction":"none"},
            {"id":"c","width_mm":18,"height_mm":18,"qty":1,"rotation":"forbid","pattern_direction":"none"}
        ]
    })).unwrap();
    let part = |id: &str, instance, x, y, w, h| Placement {
        item_id: id.into(),
        instance,
        ..at(x, y, w, h)
    };
    let sheet = Solution {
        stock_id: "first".into(),
        index: 0,
        width_mm: 100.0,
        height_mm: 100.0,
        trim_mm: req.params.trim_mm,
        placements: vec![
            part("a", 1, 0., 0., 58., 38.),
            part("b", 1, 60., 0., 38., 58.),
            part("a", 2, 40., 60., 58., 38.),
            part("b", 2, 0., 40., 38., 58.),
            part("c", 1, 40., 40., 18., 18.),
        ],
    };
    let old = std::slice::from_ref(&sheet);
    assert!(valid_sheet(&sheet, 2.0, false));
    assert!(!valid_sheet(&sheet, 2.0, true));
    assert!(finish(&req, old, None, &[]).is_none());
    let mut spare = req.stock[0].clone();
    spare.id = "second".into();
    req.stock.push(spare);
    let repaired = finish(&req, old, None, &[]).unwrap();
    assert_eq!(repaired.len(), 2);
    assert_eq!(repaired[0].stock_id, "first");
    assert_eq!(repaired[1].stock_id, "second");
    assert!(repaired
        .iter()
        .all(|s| s.index == 0 && valid_sheet(s, 2.0, true)));
    let ids = |sheets: &[Solution]| {
        let mut keys = sheets
            .iter()
            .flat_map(|s| &s.placements)
            .map(|p| (p.item_id.clone(), p.instance, p.rotated))
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys
    };
    assert_eq!(ids(old), ids(&repaired));
    req.stock.pop();
    for qty in [None, Some(0), Some(2)] {
        req.stock[0].qty = qty;
        let result = finish(&req, old, None, &[]).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[1].index, 1);
        assert!(result
            .iter()
            .all(|s| s.stock_id == "first" && valid_sheet(s, 2.0, true)));
        assert_eq!(ids(old), ids(&result));
        assert!(batches::with_spare(&req, &result).is_none());
    }
    req.params.layout_mode = Some(LayoutMode::Nested);
    assert!(finish(&req, old, None, &[]).is_none_or(|s| s.len() == 1));
}

#[test]
fn nested_cycles_preserve_locks_and_recover_original_sizes() {
    // Both the whole sheet and the 200 x 200 centre need a ring.
    // The first small vertical and horizontal parts have the same
    // input dimensions, but only one may turn.
    let board = Board {
        w: 1000,
        h: 1000,
        gap: 10,
    };
    for delta in [0, 1] {
        let pieces = [
            (600 - delta, 400, false),
            (400, 600, false),
            (600, 400, false),
            (400, 600, false),
            (120, 80, false),
            (120, 80, true),
            (120, 80, false),
            (80, 120, false),
            (40, 40, false),
        ]
        .map(|(w, h, rotate)| Part { w, h, rotate });
        let job = slicing::DenseSheet::new(&pieces, board, false, false, true).unwrap();
        let solution = job.search(true).unwrap();
        check_layout(&pieces, board, &solution, 1, false);
        assert!(solution.placed.iter().any(|p| p.id == 5 && p.rotated));
        assert!(slicing::DenseSheet::new(&pieces, board, true, true, true).is_none());
        let positions = solution
            .placed
            .iter()
            .map(|p| {
                let r = p.rect;
                at(
                    r.x as f64,
                    r.y as f64,
                    (r.width() - board.gap) as f64,
                    (r.height() - board.gap) as f64,
                )
            })
            .collect::<Vec<_>>();
        assert!(!sliceable(&positions, board.gap as f64));
    }
}

#[test]
fn wide_ring_search_only_handles_exact_tilings() {
    let board = Board {
        w: 1000,
        h: 1000,
        gap: 5,
    };
    let part = Part {
        w: 100,
        h: 200,
        rotate: false,
    };
    // The earlier span search already handles a uniform 10 x 5 grid.
    let grid = Problem {
        board,
        goal: Goal::Sheet {
            slicing: false,
            protect_lead: false,
        },
        transpose: false,
        parts: vec![part; 50],
        source: Vec::new(),
    };
    check_partition(
        &grid.parts,
        board,
        &skyline::tile(&grid, 1, CutQuality::Fast).unwrap(),
        1,
    );

    // Split each rectangle of two nested rings into five narrow strips.
    let mut pieces = [
        (600, 400),
        (400, 600),
        (600, 400),
        (400, 600),
        (120, 80),
        (80, 120),
        (120, 80),
        (80, 120),
        (40, 40),
    ]
    .into_iter()
    .flat_map(|(w, h)| {
        [Part {
            w: w / 5,
            h,
            rotate: false,
        }; 5]
    })
    .collect::<Vec<_>>();
    let job = slicing::DenseSheet::new(&pieces, board, false, false, true).unwrap();
    check_layout(&pieces, board, &job.search(true).unwrap(), 1, false);
    pieces[0].w -= 1;
    assert!(slicing::DenseSheet::new(&pieces, board, false, false, true).is_none());
    assert!(
        slicing::DenseSheet::new(&[Part { h: 100, ..part }; 100], board, false, false, true)
            .is_none()
    );
}

#[test]
fn reserving_a_strip_keeps_the_same_parts_on_the_sheet() {
    // Three identical squares in an L. The fourth belongs to a different
    // sheet. A straight row saves a strip and has the same contact length.
    let board = Board {
        w: 1_000_000,
        h: 1_000_000,
        gap: 5_000,
    };
    let mut p = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        transpose: false,
        parts: vec![
            Part {
                w: 200_000,
                h: 200_000,
                rotate: false
            };
            4
        ],
        source: vec![],
    };
    let square = |id, x, y| Placed {
        id,
        rotated: false,
        rect: Rect {
            x,
            y,
            right: x + 200_000,
            bottom: y + 200_000,
        },
    };
    let row = Layout {
        placed: vec![
            square(3, 0, 0),
            square(1, 200_000, 0),
            square(2, 0, 200_000),
        ],
        ends: vec![3],
    };
    assert!(offcuts::reserve_strip(&p, &row, &mut 0).is_none());
    let mut budget = 1;
    assert!(offcuts::reserve_strip(&p, &row, &mut budget).is_none());
    assert_eq!(budget, 0);
    for slicing in [false, true] {
        p.goal = Goal::Sheet {
            slicing,
            protect_lead: false,
        };
        let mut budget = 48_000;
        let mut answer = offcuts::reserve_strip(&p, &row, &mut budget).unwrap();
        assert!(budget < 48_000);
        let before = Score::measure(&p, &row, &mut Vec::new());
        let after = Score::measure(&p, &answer, &mut Vec::new());
        assert!(after.keeps_offcuts(before) && after.bbox < before.bbox);
        assert_eq!(after.corner, area(800_000, 995_000));
        assert_eq!(after.usable_corner, area(795_000, 995_000));
        assert_eq!(reinsert::shared(&answer.placed, board.gap), 390_000);
        // Verify the exact set of global ids and the actual saw cuts.
        assert!(answer.placed.iter().all(|x| (1..=3).contains(&x.id)));
        for piece in &mut answer.placed {
            piece.id -= 1;
        }
        check_layout(&p.parts[1..], board, &answer, 1, slicing);
    }
    p.goal = Goal::Feed { explicit: true };
    assert!(offcuts::reserve_strip(&p, &row, &mut 48_000).is_none());
}

#[test]
fn closing_a_sheet_can_require_an_exchange_between_two_other_sheets() {
    // All widths include a 2-unit gap. The first and third sheets
    // each have room for 12. Neither can take the incoming 24 alone.
    // Together they can make 60+16+24 and 72+28. The other three
    // sheets are full, with IDs interleaved across the input.
    let board = Board {
        w: 100,
        h: 100,
        gap: 2,
    };
    let mut p = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: true,
        },
        transpose: false,
        parts: vec![
            Part {
                w: 20,
                h: 100,
                rotate: false
            };
            20
        ],
        source: vec![],
    };
    let mut old = Layout::default();
    for widths in [
        &[60, 28][..],
        &[24],
        &[72, 16],
        &[20; 5],
        &[20; 5],
        &[20; 5],
    ] {
        let mut x = 0;
        for &w in widths {
            let id = (old.placed.len() * 7) % 20;
            p.parts[id].w = w;
            old.placed.push(Placed {
                id,
                rotated: false,
                rect: Rect {
                    x,
                    y: 0,
                    right: x + w,
                    bottom: 100,
                },
            });
            x += w;
        }
        old.ends.push(old.placed.len());
    }
    for slicing in [false, true] {
        p.goal = Goal::Sheet {
            slicing,
            protect_lead: true,
        };
        let out = slicing::empty_sheet(&p, &old).unwrap();
        assert_eq!(out.ends.len(), 5);
        let mut ids = [false; 20];
        for sheet in out.sheets() {
            let mut cuts = Vec::new();
            for z in sheet {
                assert!(!std::mem::replace(&mut ids[z.id], true));
                let r = z.rect;
                assert!(!z.rotated);
                assert_eq!((r.width(), r.height()), (p.parts[z.id].w, 100));
                cuts.push(at(r.x as f64, r.y as f64, (r.width() - 2) as f64, 98.0));
            }
            assert!(valid_load(&cuts, 98.0, 98.0, 2.0));
            assert!(sliceable(&cuts, 2.0));
        }
        assert!(ids.into_iter().all(|v| v));
    }
    // An extra mandatory copy is still pending. Once it is placed on
    // the target sheet, moving just the first piece would lose it.
    p.parts.push(Part {
        w: 5,
        h: 100,
        rotate: false,
    });
    assert!(slicing::empty_sheet(&p, &old).is_none());
    old.placed.insert(
        3,
        Placed {
            id: 20,
            rotated: false,
            rect: Rect {
                x: 24,
                y: 0,
                right: 29,
                bottom: 100,
            },
        },
    );
    for end in &mut old.ends[1..] {
        *end += 1;
    }
    assert!(slicing::empty_sheet(&p, &old).is_none());
    assert_eq!(old.ends, [2, 4, 6, 11, 16, 21]);
    assert_eq!(old.placed[2].rect.right, 24);
    assert_eq!(old.placed[3].id, 20);

    // Both transfers can be made without an exchange. After the
    // first move, the second receiver has more room (12 versus 5).
    p.parts[0].w = 43;
    old.placed[0].rect.right = 43;
    old.placed[1].rect.x = 43;
    old.placed[1].rect.right = 71;
    let split = slicing::empty_sheet(&p, &old).unwrap();
    assert_eq!(split.ends, [3, 6, 11, 16, 21]);
    assert!(split.placed[..3].iter().any(|z| z.id == old.placed[2].id));
    assert!(split.placed[3..6].iter().any(|z| z.id == 20));

    // Leave only one receiver with 29 units free. Now it must take
    // both pieces, including the final one that fits exactly.
    let last = &mut old.placed[5];
    p.parts[last.id].w = 28;
    last.rect.right = 100;
    let out = slicing::empty_sheet(&p, &old).unwrap();
    assert_eq!(out.ends, [4, 6, 11, 16, 21]);
    let mut ids = out.placed.iter().map(|z| z.id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, (0..21).collect::<Vec<_>>());
}

#[test]
fn changing_the_priority_of_slender_parts_can_close_the_last_sheet() {
    // Two small generated jobs. Neither the area orders nor their
    // normal variations place all the pieces on one sheet.
    let board = Board {
        w: 32,
        h: 48,
        gap: 1,
    };
    for (slicing, dims) in [
        (
            false,
            [
                (9, 18, true),
                (8, 27, true),
                (14, 20, true),
                (15, 15, true),
                (10, 24, true),
                (15, 9, true),
                (16, 10, false),
            ],
        ),
        (
            true,
            [
                (7, 4, true),
                (13, 10, false),
                (5, 20, false),
                (14, 23, true),
                (14, 20, false),
                (10, 18, true),
                (14, 20, false),
            ],
        ),
    ] {
        let parts = dims.map(|(w, h, rotate)| Part { w, h, rotate });
        let mut search = search::Search::new(parts.len(), 1_000_000);
        let mut trial = Layout::default();
        for index in 0..24 {
            assert!(!search.construct(&parts, board, index, slicing, 1, &mut trial));
        }
        let out = search::alternate_orders(&parts, board, slicing, 1).unwrap();
        check_layout(&parts, board, &out, 1, slicing);
        assert!(out.placed.iter().any(|p| p.rotated));
        assert!(search::alternate_orders(&parts, board, slicing, 13).is_none());
        let larger = [Part {
            w: board.w,
            h: board.h,
            rotate: false,
        }; 7];
        assert!(search::alternate_orders(&larger, board, slicing, 1).is_none());
    }
}

#[test]
fn three_transfers_can_clear_a_sheet_only_as_a_chain() {
    // All parts fill the height. The 40 strip needs 30 to leave,
    // the 30 strip needs 20 to leave, and only the last sheet has 20 spare.
    let board = Board {
        w: 100,
        h: 100,
        gap: 2,
    };
    let mut p = Problem {
        board,
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: true,
        },
        transpose: false,
        parts: Vec::new(),
        source: Vec::new(),
    };
    let mut old = Layout::default();
    for widths in [&[40][..], &[60, 30], &[70, 20], &[80]] {
        let mut x = 0;
        for &w in widths {
            let id = p.parts.len();
            p.parts.push(Part {
                w,
                h: 100,
                rotate: false,
            });
            old.placed.push(Placed {
                id,
                rotated: false,
                rect: Rect {
                    x,
                    y: 0,
                    right: x + w,
                    bottom: 100,
                },
            });
            x += w;
        }
        old.ends.push(p.parts.len());
    }
    let out = slicing::exchange::close(&p, &old).unwrap();
    check_partition(&p.parts, board, &out, 3);
    for (row, wanted) in out.sheets().zip([[0, 1], [2, 3], [4, 5]]) {
        let mut a = row.iter().map(|z| z.id).collect::<Vec<_>>();
        a.sort_unstable();
        assert_eq!(a, wanted);
    }
    // A chain with no vacant slot at the end must be discarded.
    p.parts[5].w += 1;
    old.placed[5].rect.right += 1;
    assert!(slicing::exchange::close(&p, &old).is_none());
    assert_eq!(old.ends, [1, 3, 5, 6]);
    assert_eq!(old.placed[0].rect.right, 40);
}

#[test]
fn late_search_can_move_corners_past_a_billing_threshold() {
    // Two pairs of locked parts. The two 470 mm wide pieces need
    // a diagonal gap on the short load. They can differ by 60 mm in X
    // at the edges of a 1000 mm table. Their required Y gap is 80 mm.
    let mut req: OptimizeRequest = serde_json::from_value(serde_json::json!({
        "units":"mm",
        "params":{"layout_mode":"vacuum_table","objective":"min_sheets","kerf_mm":100,
                  "spacing_mm":0,"vacuum":{"algorithm":"min_film"},
                  "trim_mm":{"left":0,"right":0,"top":0,"bottom":0}},
        "stock":[{"id":"s","width_mm":1000,"height_mm":2800,"qty":2}],
        "items":[{"id":"a","width_mm":470,"height_mm":1090,"qty":1,
                  "rotation":"forbid","pattern_direction":"none"},
                 {"id":"b","width_mm":470,"height_mm":620,"qty":1,
                  "rotation":"forbid","pattern_direction":"none"},
                 {"id":"c","width_mm":1000,"height_mm":1350,"qty":2,
                  "rotation":"forbid","pattern_direction":"none"}]
    }))
    .unwrap();
    let mut source = vec![Solution {
        stock_id: "s".into(),
        index: 0,
        width_mm: 1000.,
        height_mm: 2800.,
        trim_mm: req.params.trim_mm,
        placements: vec![
            Placement {
                item_id: "a".into(),
                ..at(0., 0., 470., 1090.)
            },
            Placement {
                item_id: "b".into(),
                ..at(0., 1190., 470., 620.)
            },
        ],
    }];
    source.push(Solution {
        stock_id: "s".into(),
        index: 1,
        width_mm: 1000.,
        height_mm: 2800.,
        trim_mm: req.params.trim_mm,
        placements: vec![
            Placement {
                item_id: "c".into(),
                ..at(0., 0., 1000., 1350.)
            },
            Placement {
                item_id: "c".into(),
                instance: 2,
                ..at(0., 1450., 1000., 1350.)
            },
        ],
    });
    for axis in [VacuumDirection::Width, VacuumDirection::Height] {
        req.params.vacuum.as_mut().unwrap().direction = Some(axis);
        let (p, old) = Problem::read(&req, &source, Some(axis), &[]).unwrap();
        let initial = Score::measure(&p, &old, &mut Vec::new());
        assert_eq!((initial.sheets, initial.marks), (2, 4));
        let next = relax::improve(&p, &old).unwrap();
        let score = Score::measure(&p, &next, &mut Vec::new());
        assert_eq!((score.sheets, score.marks), (2, 3));
        let result = p.emit(&next, &source, &old).unwrap();
        assert_eq!(result.iter().map(|s| s.placements.len()).sum::<usize>(), 4);
        for sheet in &result {
            assert!(valid_sheet(sheet, 100., false));
            assert!(sheet.placements.iter().all(|q| !q.rotated));
        }
    }
}

#[test]
fn turning_an_entire_group_keeps_a_locked_square_upright() {
    let mut p = Problem {
        goal: Goal::Sheet {
            slicing: true,
            protect_lead: false,
        },
        board: Board {
            w: 180_000,
            h: 100_000,
            gap: 0,
        },
        parts: vec![
            Part {
                w: 35_000,
                h: 35_000,
                rotate: false,
            },
            Part {
                w: 45_000,
                h: 35_000,
                rotate: true,
            },
        ],
        transpose: false,
        source: vec![],
    };
    let row = Layout {
        placed: vec![
            Placed {
                id: 0,
                rotated: false,
                rect: Rect {
                    x: 0,
                    y: 0,
                    right: 35_000,
                    bottom: 35_000,
                },
            },
            Placed {
                id: 1,
                rotated: false,
                rect: Rect {
                    x: 35_000,
                    y: 0,
                    right: 80_000,
                    bottom: 35_000,
                },
            },
        ],
        ends: vec![2],
    };
    let turned = offcuts::turn(&p, &row).unwrap();
    assert!(!turned.placed[0].rotated);
    assert!(turned.placed[1].rotated);
    assert_eq!(turned.placed[1].rect.height(), 45_000);
    let initial = Score::measure(&p, &row, &mut Vec::new());
    let improved = Score::measure(&p, &turned, &mut Vec::new());
    assert!(improved.usable_corner > initial.usable_corner);
    assert_eq!(initial.bbox, improved.bbox);

    p.parts[1].rotate = false;
    assert!(offcuts::turn(&p, &row).is_none());
    p.parts[1].rotate = true;
    p.goal = Goal::Feed { explicit: true };
    assert!(offcuts::turn(&p, &row).is_none());
}

#[test]
fn short_first_film_search_never_opens_an_empty_page() {
    for top in [0., 800.] {
        let board = Board {
            w: 1_000_000,
            h: 2_800_000 - (top * 1000.) as u32,
            gap: 0,
        };
        let meter = FilmMeter::new(
            1000.,
            2800.,
            Trim {
                top,
                bottom: 0.,
                left: 0.,
                right: 0.,
            },
        );
        let [a, b] = meter.lengths_before_marks();
        let pages = [
            Board {
                h: units(a).unwrap(),
                ..board
            },
            Board {
                h: units(b).unwrap(),
                ..board
            },
            board,
        ];
        let parts = [900_000, 900_000, 1_000_000]
            .map(|h| Part {
                w: board.w,
                h,
                rotate: false,
            })
            .to_vec();
        let problem = Problem {
            board,
            goal: Goal::Film {
                meter,
                along_x: false,
            },
            transpose: false,
            parts,
            source: Vec::new(),
        };
        // All pieces are too tall for the first page. The same order
        // without that page fits, so an illicit close would be observable.
        assert!(skyline::film(&problem, &pages[1..], 0, &mut 100_000).is_some());
        for guide in 0..skyline::FILM_TRIALS {
            assert!(skyline::film(&problem, &pages, guide, &mut 100_000).is_none());
        }
        let mut old = Layout::default();
        for (id, p) in problem.parts.iter().enumerate() {
            old.placed.push(Placed {
                id,
                rotated: false,
                rect: Rect {
                    x: 0,
                    y: 0,
                    right: p.w,
                    bottom: p.h,
                },
            });
            old.ends.push(old.placed.len());
        }
        if let Some(alternative) = search::target_marks(&problem, &old) {
            assert!(alternative.sheets().all(|s| !s.is_empty()));
            assert_eq!(alternative.placed.len(), 3);
            let _ = Score::measure(&problem, &alternative, &mut Vec::new());
        }
    }
}
