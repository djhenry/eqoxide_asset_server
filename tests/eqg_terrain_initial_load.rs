use eqoxide_asset_server::eqg::{
    terrain_hierarchy::Q32Hierarchy,
    terrain_initial_load::{
        prepare_initial_load_53rz, prepare_q16_initial_load_53rz, InitialLoadError, Q16TileInput,
        Q32LoadLimits, Q32PreparedTile, Q32TileInput,
    },
    terrain_leaf_states::Q32QuadFlags,
    terrain_neighbors::Q32Neighbors,
    terrain_preparation::{prepare_self_53rz, PreparationError, Q32WorkingView},
    terrain_split_stage::SplitPreparationError,
};

fn tile(coordinate: [i32; 2], height: f32) -> Q32TileInput {
    Q32TileInput {
        coordinate,
        heights: [[height; 33]; 33],
        flags: [[0; 32]; 32],
    }
}
fn limits() -> Q32LoadLimits {
    Q32LoadLimits::default()
}

#[test]
fn empty_is_only_an_empty_supplied_set() {
    assert!(prepare_initial_load_53rz(&[], &limits())
        .unwrap()
        .is_empty());
}

#[test]
fn signed_order_sparse_membership_and_full_pair_identity() {
    let input = vec![tile([1, -1000], 3.0), tile([-1, 5], 7.0), tile([0, 0], 2.0)];
    let output = prepare_initial_load_53rz(&input, &limits()).unwrap();
    assert_eq!(
        output.iter().map(|t| t.coordinate()).collect::<Vec<_>>(),
        [[-1, 5], [0, 0], [1, -1000]]
    );
    for (t, expected) in output.iter().zip([7.0, 2.0, 3.0]) {
        assert_eq!(t.prepared(), 1);
        assert_eq!(t.heights()[0][0], expected);
        assert_eq!(t.triangles(), [[1056, 32, 0], [32, 1056, 1088]]);
    }
    let reordered = vec![input[2].clone(), input[0].clone(), input[1].clone()];
    let second = prepare_initial_load_53rz(&reordered, &limits()).unwrap();
    for (a, b) in output.iter().zip(&second) {
        assert_eq!(a.coordinate(), b.coordinate());
        assert_eq!(
            a.heights().map(|r| r.map(f32::to_bits)),
            b.heights().map(|r| r.map(f32::to_bits))
        );
        assert_eq!(a.flags(), b.flags());
        assert_eq!(a.states(), b.states());
        assert_eq!(a.triangles(), b.triangles());
    }
}

#[test]
fn all_seams_finish_before_any_update_and_north_wins_corner() {
    let mut a = tile([0, 0], 0.0);
    let mut n = tile([0, 1], 20.0);
    let mut e = tile([1, 0], 10.0);
    let mut ne = tile([1, 1], 30.0);
    for t in [&mut a, &mut n, &mut e, &mut ne] {
        t.flags = [[4; 32]; 32];
    }
    n.heights[0][32] = 123.0;
    e.heights[32][0] = 456.0;
    ne.heights[0][0] = 789.0;
    let input = vec![ne, a, e, n];
    let output = prepare_initial_load_53rz(&input, &limits()).unwrap();
    let first = &output[0];
    assert_eq!(first.coordinate(), [0, 0]);
    assert_eq!(first.heights()[32][32], 123.0);
    assert_eq!(first.heights()[12][32], 10.0);
    assert_eq!(first.heights()[32][12], 20.0);
    assert_eq!(output[1].heights()[0][32], 789.0);
    assert_eq!(first.triangles().len(), 2048);
    assert_eq!(input[3].heights[0][32], 123.0);
    assert_eq!(input[1].heights[32][32], 0.0);
}

#[test]
fn shared_preparation_reuses_neighbor_state_instead_of_resetting_each_self() {
    let hierarchy = Q32Hierarchy::try_new().unwrap();
    let topology = Q32Neighbors::try_new().unwrap();
    let mut input = vec![tile([0, 0], 0.0), tile([1, 0], 0.0)];
    input[0].heights[16][16] = 16.0;
    input[1].heights[9][7] = 5.0;
    input[1].flags[5][4] = 1;
    let output = prepare_initial_load_53rz(&input, &limits()).unwrap();
    let mut a = input[0].clone();
    let mut e = input[1].clone();
    for y in 0..33 {
        a.heights[y][32] = e.heights[y][0];
    }
    let mut sa = [[0; 2048]; 2];
    let mut se = sa;
    let mut pa = 0;
    let mut pe = 0;
    let mut view = Q32WorkingView {
        heights: &mut a.heights,
        flags: &mut a.flags,
        states: &mut sa,
        prepared: &mut pa,
        local_tolerance: 10.0,
        override_tolerance: 4294967296.0,
    };
    let ea = prepare_self_53rz(
        &hierarchy,
        &topology,
        1.0,
        &mut view,
        &mut [
            Some(Q32WorkingView {
                heights: &mut e.heights,
                flags: &mut e.flags,
                states: &mut se,
                prepared: &mut pe,
                local_tolerance: 10.0,
                override_tolerance: 4294967296.0,
            }),
            None,
            None,
        ],
    )
    .unwrap();
    assert_eq!(pe, 1);
    let ee = prepare_self_53rz(
        &hierarchy,
        &topology,
        1.0,
        &mut Q32WorkingView {
            heights: &mut e.heights,
            flags: &mut e.flags,
            states: &mut se,
            prepared: &mut pe,
            local_tolerance: 10.0,
            override_tolerance: 4294967296.0,
        },
        &mut [None, None, None],
    )
    .unwrap();
    assert_eq!(output[0].states(), &sa);
    assert_eq!(output[1].states(), &se);
    assert_eq!(output[0].triangles(), ea.triangles());
    assert_eq!(output[1].triangles(), ee.triangles());
    assert_eq!(output[0].flags(), &a.flags);
    assert_eq!(output[1].flags(), &e.flags);
    assert_eq!(output[0].heights(), &a.heights);
    assert_eq!(output[1].heights(), &e.heights);
}

#[test]
fn duplicate_bounds_and_tile_budget_are_explicit_refusals() {
    assert!(matches!(
        prepare_initial_load_53rz(&[tile([0, 0], 0.0), tile([0, 0], 1.0)], &limits()),
        Err(InitialLoadError::Duplicate { coordinate: [0, 0] })
    ));
    assert!(matches!(
        prepare_initial_load_53rz(&[tile([200001, 0], 0.0)], &limits()),
        Err(InitialLoadError::Coordinate {
            coordinate: [200001, 0]
        })
    ));
    assert!(matches!(
        prepare_initial_load_53rz(
            &[tile([0, 0], 0.0)],
            &Q32LoadLimits {
                max_tiles: 0,
                ..limits()
            }
        ),
        Err(InitialLoadError::TileLimit {
            requested: 1,
            limit: 0
        })
    ));
    let output = prepare_initial_load_53rz(&[tile([-200000, 200000], 0.0)], &limits()).unwrap();
    assert_eq!(output[0].coordinate(), [-200000, 200000]);
}

#[test]
fn late_refusal_keeps_all_input_bits_and_reports_actual_update() {
    let mut input = vec![tile([0, 0], 2.0), tile([9, 9], 3.0)];
    input[1].heights[0][32] = f32::from_bits(0x7fc01234);
    let before = input
        .iter()
        .map(|t| (t.heights.map(|r| r.map(f32::to_bits)), t.flags))
        .collect::<Vec<_>>();
    assert!(matches!(
        prepare_initial_load_53rz(&input, &limits()),
        Err(InitialLoadError::Preparation {
            coordinate: [9, 9],
            context_coordinate: Some([9, 9]),
            ..
        })
    ));
    let after = input
        .iter()
        .map(|t| (t.heights.map(|r| r.map(f32::to_bits)), t.flags))
        .collect::<Vec<_>>();
    assert_eq!(before, after);
    input[1].heights[0][32] = 3.0;
    assert!(matches!(
        prepare_initial_load_53rz(
            &input,
            &Q32LoadLimits {
                max_triangles: 3,
                ..limits()
            }
        ),
        Err(InitialLoadError::TriangleLimit {
            coordinate: [9, 9],
            requested: 4,
            limit: 3
        })
    ));
    assert_eq!(
        prepare_initial_load_53rz(
            &input,
            &Q32LoadLimits {
                max_triangles: 4,
                ..limits()
            }
        )
        .unwrap()
        .len(),
        2
    );
}

#[test]
fn actual_empty_emission_fits_zero_triangle_budget() {
    let mut input = tile([0, 0], 4.0);
    input.flags = [[0xff; 32]; 32];
    let output = prepare_initial_load_53rz(
        &[input],
        &Q32LoadLimits {
            max_triangles: 0,
            ..limits()
        },
    )
    .unwrap();
    assert!(output[0].triangles().is_empty());
    assert_eq!(output[0].flags(), &[[0x7f; 32]; 32]);
}

#[test]
fn neighbor_failure_display_labels_update_and_working_context() {
    let mut input = vec![tile([4, 6], 0.0), tile([5, 6], 0.0)];
    input[1].heights[16][16] = f32::from_bits(0x7fc0_1234);
    let error = prepare_initial_load_53rz(&input, &limits()).unwrap_err();
    assert!(
        matches!(
            &error,
            InitialLoadError::Preparation {
                coordinate: [4, 6],
                source: PreparationError::Split(SplitPreparationError::Height { context: 1, .. }),
                ..
            }
        ),
        "{error:?}"
    );
    let text = error.to_string();
    assert!(
        text.contains("update [4, 6]") && text.contains("working context Some([5, 6])"),
        "{text}"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct InputBits {
    coordinate: [i32; 2],
    heights: [[u32; 33]; 33],
    flags: Q32QuadFlags,
}

fn input_bits(input: &[Q32TileInput]) -> Vec<InputBits> {
    input
        .iter()
        .map(|t| InputBits {
            coordinate: t.coordinate,
            heights: t.heights.map(|r| r.map(f32::to_bits)),
            flags: t.flags,
        })
        .collect()
}

fn assert_snapshots_equal(a: &[Q32PreparedTile], b: &[Q32PreparedTile]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.coordinate(), b.coordinate());
        assert_eq!(
            a.heights().map(|r| r.map(f32::to_bits)),
            b.heights().map(|r| r.map(f32::to_bits))
        );
        assert_eq!(a.flags(), b.flags());
        assert_eq!(a.states(), b.states());
        assert_eq!(a.prepared(), b.prepared());
        assert_eq!(a.triangles(), b.triangles());
    }
}

#[test]
fn used_interior_nan_identifies_each_working_context_without_changing_inputs() {
    let coordinates = [[4, 6], [5, 6], [4, 7], [5, 7]];
    for context in 0..4 {
        for present in 0u8..8 {
            if context != 0 && present & (1 << (context - 1)) == 0 {
                continue;
            }
            // Preceding storage and absent slots must not renumber working contexts.
            let mut input = vec![tile([-20, -20], 0.0), tile(coordinates[0], 0.0)];
            for (neighbor, coordinate) in coordinates.iter().enumerate().skip(1) {
                if present & (1 << (neighbor - 1)) != 0 {
                    input.push(tile(*coordinate, 0.0));
                }
            }
            let failing = input
                .iter_mut()
                .find(|t| t.coordinate == coordinates[context])
                .unwrap();
            failing.heights[16][16] = f32::from_bits(0x7fc0_1234 + context as u32);
            for _ in 0..input.len() {
                let before = input_bits(&input);
                let error = prepare_initial_load_53rz(&input, &limits()).unwrap_err();
                let text = error.to_string();
                let nested = std::error::Error::source(&error)
                    .expect("preparation source is retained")
                    .to_string();
                let InitialLoadError::Preparation {
                    coordinate,
                    context_coordinate,
                    source,
                } = error
                else {
                    panic!("expected preparation failure: {text}");
                };
                assert_eq!(coordinate, [4, 6], "{text}");
                assert_eq!(context_coordinate, Some(coordinates[context]), "{text}");
                assert!(
                    matches!(source, PreparationError::Split(SplitPreparationError::Height {context: actual, ..}) if actual == context),
                    "{source:?}"
                );
                assert_eq!(nested, source.to_string());
                assert!(text.contains("update [4, 6]") && text.contains("working context"));
                assert_eq!(before, input_bits(&input));
                input.rotate_left(1);
            }
        }
    }
}

#[test]
fn copied_boundary_nan_reports_failing_self_view_not_original_sample_owner() {
    let mut input = vec![tile([4, 6], 0.0), tile([5, 6], 0.0)];
    input[1].heights[0][0] = f32::from_bits(0x7fc0_abcd);
    let before = input_bits(&input);
    let error = prepare_initial_load_53rz(&input, &limits()).unwrap_err();
    assert!(
        matches!(
            error,
            InitialLoadError::Preparation {
                coordinate: [4, 6],
                context_coordinate: Some([4, 6]),
                source: PreparationError::Split(SplitPreparationError::Height { context: 0, .. }),
            }
        ),
        "{error:?}"
    );
    assert_eq!(before, input_bits(&input));
}

#[test]
fn sparse_seams_preserve_raw_north_corner_without_direct_northeast_copy() {
    // Cases are east-only, north-only, NE-only and an L with east absent.
    for (present, right, top, corner) in [
        ([true, false, false], 10.0, 0.0, 456.0),
        ([false, true, false], 0.0, 20.0, 123.0),
        ([false, false, true], 0.0, 0.0, 0.0),
        ([false, true, true], 0.0, 20.0, 123.0),
    ] {
        let mut tiles = [
            tile([0, 0], 0.0),
            tile([1, 0], 10.0),
            tile([0, 1], 20.0),
            tile([1, 1], 30.0),
        ];
        for t in &mut tiles {
            t.flags = [[4; 32]; 32];
        }
        tiles[1].heights[32][0] = 456.0;
        tiles[2].heights[0][32] = 123.0;
        tiles[3].heights[0][0] = 789.0;
        let mut input = vec![tiles[0].clone()];
        for (i, include) in present.into_iter().enumerate() {
            if include {
                input.push(tiles[i + 1].clone());
            }
        }
        let before = input_bits(&input);
        let output = prepare_initial_load_53rz(&input, &limits()).unwrap();
        let first = &output[0];
        assert_eq!(first.coordinate(), [0, 0]);
        assert_eq!(first.heights()[12][32], right, "{present:?}");
        assert_eq!(first.heights()[32][12], top, "{present:?}");
        assert_eq!(first.heights()[32][32], corner, "{present:?}");
        if present == [false, true, true] {
            let north = output.iter().find(|t| t.coordinate() == [0, 1]).unwrap();
            assert_eq!(north.heights()[0][32], 789.0);
            assert_ne!(first.heights()[32][32], north.heights()[0][32]);
        }
        assert_eq!(before, input_bits(&input));
        input.reverse();
        let reversed_before = input_bits(&input);
        let reversed = prepare_initial_load_53rz(&input, &limits()).unwrap();
        assert_snapshots_equal(&output, &reversed);
        assert_eq!(reversed_before, input_bits(&input));
    }
}

#[test]
fn identical_and_separated_duplicate_pairs_are_refused_in_any_input_order() {
    for mut input in [
        vec![tile([0, 1], 7.0), tile([0, 1], 7.0)],
        vec![tile([0, 1], 7.0), tile([1, 0], 9.0), tile([0, 1], 7.0)],
        vec![tile([0, 1], 7.0), tile([1, 0], 9.0), tile([0, 1], 11.0)],
    ] {
        for _ in 0..input.len() {
            let before = input_bits(&input);
            assert!(matches!(
                prepare_initial_load_53rz(&input, &limits()),
                Err(InitialLoadError::Duplicate { coordinate: [0, 1] })
            ));
            assert_eq!(before, input_bits(&input));
            input.rotate_left(1);
        }
    }
}

#[test]
fn tile_budget_precedes_coordinate_and_duplicate_validation() {
    for input in [
        vec![tile([200001, 0], 0.0)],
        vec![tile([0, 0], 0.0), tile([0, 0], 0.0)],
    ] {
        let before = input_bits(&input);
        assert!(
            matches!(prepare_initial_load_53rz(&input, &Q32LoadLimits {max_tiles: 0, ..limits()}),
            Err(InitialLoadError::TileLimit { requested, limit: 0 }) if requested == input.len())
        );
        assert_eq!(before, input_bits(&input));
    }
}

fn q16_tile(coordinate: [i32; 2], height: f32) -> Q16TileInput {
    Q16TileInput {
        coordinate,
        heights: [[height; 17]; 17],
        flags: [[0; 16]; 16],
    }
}

#[test]
fn q16_flat_tile_uses_17_wide_indices_and_512_state_slots() {
    let result = prepare_q16_initial_load_53rz(&[q16_tile([1, -2], 5.0)], &limits()).unwrap();
    let tile = &result[0];
    assert_eq!(tile.coordinate(), [1, -2]);
    assert_eq!(tile.heights(), &[[5.0; 17]; 17]);
    assert_eq!(tile.states().map(|tree| tree.len()), [512; 2]);
    assert_eq!(tile.prepared(), 1);
    assert_eq!(tile.triangles(), [[272, 16, 0], [16, 272, 288]]);
    for (y, row) in tile.flags().iter().enumerate() {
        for (x, &flag) in row.iter().enumerate() {
            assert_eq!(flag, if x + y == 15 { 0x80 } else { 0 });
        }
    }
}

#[test]
fn q16_forced_detail_omits_hole_and_keeps_ordered_seam_corners() {
    let hole = [11, 7];
    let mut sw = q16_tile([0, 0], 0.0);
    let mut n = q16_tile([0, 1], 20.0);
    let mut e = q16_tile([1, 0], 10.0);
    let mut ne = q16_tile([1, 1], 30.0);
    for t in [&mut sw, &mut n, &mut e, &mut ne] {
        t.flags = [[4; 16]; 16];
    }
    sw.flags[hole[1]][hole[0]] = 5;
    n.heights[0][16] = 123.0;
    e.heights[16][0] = 456.0;
    ne.heights[0][0] = 789.0;
    let input = [ne, sw, e, n];

    let result = prepare_q16_initial_load_53rz(&input, &limits()).unwrap();
    let tile = &result[0];
    assert_eq!(tile.coordinate(), [0, 0]);
    assert_eq!(tile.heights()[16][16], 123.0);
    assert_eq!(tile.heights()[12][16], 10.0);
    assert_eq!(tile.heights()[16][12], 20.0);
    assert_eq!(result[1].heights()[0][16], 789.0);
    assert_eq!(input[1].heights[16][16], 0.0);
    assert_eq!(input[3].heights[0][16], 123.0);
    assert_eq!(tile.flags()[hole[1]][hole[0]] & 0x7f, 5);
    assert_eq!(tile.triangles().len(), 510);
    let mut counts = [[0; 16]; 16];
    for tri in tile.triangles() {
        let xs = tri.map(|index| usize::from(index % 17));
        let ys = tri.map(|index| usize::from(index / 17));
        let x = xs.into_iter().min().unwrap();
        let y = ys.into_iter().min().unwrap();
        assert_eq!(xs.into_iter().max().unwrap(), x + 1);
        assert_eq!(ys.into_iter().max().unwrap(), y + 1);
        counts[y][x] += 1;
    }
    for (y, row) in counts.iter().enumerate() {
        for (x, &count) in row.iter().enumerate() {
            assert_eq!(count, if [x, y] == hole { 0 } else { 2 });
        }
    }
}

#[test]
fn q16_refuses_after_actual_emission_without_changing_input() {
    let mut input = [q16_tile([0, 0], 1.0), q16_tile([2, 2], -3.0)];
    input[1].heights[0][16] = f32::from_bits(0x7fc01234);
    let bits = input[1].heights[0][16].to_bits();
    assert!(matches!(
        prepare_q16_initial_load_53rz(&input, &limits()),
        Err(InitialLoadError::Preparation {
            coordinate: [2, 2],
            context_coordinate: Some([2, 2]),
            ..
        })
    ));
    assert_eq!(input[1].heights[0][16].to_bits(), bits);
    input[1].heights[0][16] = -3.0;
    assert!(matches!(
        prepare_q16_initial_load_53rz(
            &input,
            &Q32LoadLimits {
                max_triangles: 3,
                ..limits()
            }
        ),
        Err(InitialLoadError::TriangleLimit {
            coordinate: [2, 2],
            requested: 4,
            limit: 3
        })
    ));
    assert_eq!(input[1].heights, [[-3.0; 17]; 17]);
}
