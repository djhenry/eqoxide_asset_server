use eqoxide_asset_server::eqg::terrain_hierarchy::{Q16Hierarchy, Q32Hierarchy, TerrainHierarchy};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn ordered_roots_and_children_preserve_source_grid_corners() {
    let hierarchy = Q32Hierarchy::try_new().unwrap();
    let expected = [
        [
            [[0, 32], [32, 0], [0, 0]],
            [[32, 0], [0, 0], [16, 16]],
            [[0, 0], [0, 32], [16, 16]],
            [[0, 0], [16, 16], [16, 0]],
            [[16, 16], [32, 0], [16, 0]],
            [[0, 32], [16, 16], [0, 16]],
            [[16, 16], [0, 0], [0, 16]],
        ],
        [
            [[32, 0], [0, 32], [32, 32]],
            [[0, 32], [32, 32], [16, 16]],
            [[32, 32], [32, 0], [16, 16]],
            [[32, 32], [16, 16], [16, 32]],
            [[16, 16], [0, 32], [16, 32]],
            [[32, 0], [16, 16], [32, 16]],
            [[16, 16], [32, 32], [32, 16]],
        ],
    ];
    for (tree, nodes) in expected.iter().enumerate() {
        for (index, corners) in nodes.iter().enumerate() {
            assert_eq!(hierarchy.node(tree, index + 1), Some(*corners));
        }
    }
}

#[test]
fn q16_uses_its_own_roots_and_node_limits() {
    let hierarchy = Q16Hierarchy::try_new().unwrap();
    assert_eq!(Q16Hierarchy::QUADS_PER_EDGE, 16);
    assert_eq!(Q16Hierarchy::FIRST_LEAF, 256);
    assert_eq!(Q16Hierarchy::NODE_END, 512);
    assert_eq!(hierarchy.node(0, 1), Some([[0, 16], [16, 0], [0, 0]]));
    assert_eq!(hierarchy.node(1, 1), Some([[16, 0], [0, 16], [16, 16]]));
    assert_eq!(hierarchy.node(0, 2), Some([[16, 0], [0, 0], [8, 8]]));
    assert_eq!(hierarchy.node(1, 7), Some([[8, 8], [16, 16], [16, 8]]));
    for tree in [0, 1] {
        assert!(hierarchy.node(tree, 255).is_some());
        assert_eq!(hierarchy.leaf_quad(tree, 255), None);
        assert!(hierarchy.leaf_quad(tree, 256).is_some());
        assert!(hierarchy.leaf_quad(tree, 511).is_some());
        assert_eq!(hierarchy.node(tree, 512), None);
        assert_eq!(hierarchy.leaf_quad(tree, 512), None);
    }
}

#[test]
fn lookup_rejects_invalid_trees_nodes_and_nonleaf_quad_requests() {
    let hierarchy = Q32Hierarchy::try_new().unwrap();
    for tree in [0, 1] {
        for index in [0, 2048, usize::MAX] {
            assert_eq!(hierarchy.node(tree, index), None);
            assert_eq!(hierarchy.leaf_quad(tree, index), None);
        }
        for index in [1, 2, 1023] {
            assert!(hierarchy.node(tree, index).is_some());
            assert_eq!(hierarchy.leaf_quad(tree, index), None);
        }
        for index in [1024, 2047] {
            assert!(hierarchy.node(tree, index).is_some());
            assert!(hierarchy.leaf_quad(tree, index).is_some());
        }
        assert!((1..2048).all(|index| hierarchy.node(tree, index).is_some()));
    }
    for tree in [2, usize::MAX] {
        for index in [0, 1, 1024, 2047, usize::MAX] {
            assert_eq!(hierarchy.node(tree, index), None);
            assert_eq!(hierarchy.leaf_quad(tree, index), None);
        }
    }
}

#[test]
fn leaves_partition_every_quad_into_two_clockwise_unit_triangles() {
    check_partition(Q16Hierarchy::try_new().unwrap(), 256..512);
    check_partition(Q32Hierarchy::try_new().unwrap(), 1024..2048);
}

fn check_partition<const Q: usize>(hierarchy: TerrainHierarchy<Q>, leaves: std::ops::Range<usize>) {
    let mut cells = BTreeMap::<[u16; 2], Vec<BTreeSet<[u16; 2]>>>::new();
    for tree in [0, 1] {
        for index in leaves.clone() {
            let corners = hierarchy.node(tree, index).unwrap();
            let min_x = corners.iter().map(|p| p[0]).min().unwrap();
            let min_y = corners.iter().map(|p| p[1]).min().unwrap();
            let max_x = corners.iter().map(|p| p[0]).max().unwrap();
            let max_y = corners.iter().map(|p| p[1]).max().unwrap();
            assert!(max_x as usize <= Q && max_y as usize <= Q);
            assert_eq!([max_x - min_x, max_y - min_y], [1, 1]);
            assert_eq!(hierarchy.leaf_quad(tree, index), Some([min_x, min_y]));
            let [p, q, r] = corners.map(|p| p.map(i32::from));
            let area = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
            assert_eq!(area, -1);
            let points = BTreeSet::from(corners);
            assert_eq!(points.len(), 3);
            cells.entry([min_x, min_y]).or_default().push(points);
        }
    }
    assert_eq!(cells.len(), Q.pow(2));
    for x in 0..Q as u16 {
        for y in 0..Q as u16 {
            let pair = &cells[&[x, y]];
            assert_eq!(pair.len(), 2);
            let common: Vec<_> = pair[0].intersection(&pair[1]).collect();
            assert_eq!(common.len(), 2);
            assert_eq!(common[0][0].abs_diff(common[1][0]), 1);
            assert_eq!(common[0][1].abs_diff(common[1][1]), 1);
        }
    }
}

#[test]
fn every_depth_preserves_clockwise_area_and_exact_parent_midpoints() {
    check_bisections(Q16Hierarchy::try_new().unwrap(), 256, 512);
    check_bisections(Q32Hierarchy::try_new().unwrap(), 1024, 2048);
}

fn check_bisections<const Q: usize>(
    hierarchy: TerrainHierarchy<Q>,
    first_leaf: usize,
    node_end: usize,
) {
    let root_area = -(Q as i32).pow(2);
    for tree in [0, 1] {
        for node in 1..node_end {
            let corners = hierarchy.node(tree, node).unwrap();
            assert!(corners
                .iter()
                .flatten()
                .all(|&coordinate| coordinate as usize <= Q));
            let [p, q, r] = corners.map(|point| point.map(i32::from));
            let area = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
            let depth = node.ilog2();
            assert_eq!(area, root_area / (1 << depth), "tree {tree}, node {node}");
            if node < first_leaf {
                // Even coordinate sums make halving exact, not truncation.
                let sum = [p[0] + q[0], p[1] + q[1]];
                assert_eq!(sum.map(|coordinate| coordinate % 2), [0, 0]);
                let midpoint = sum.map(|coordinate| (coordinate / 2) as u16);
                let [p, q, r] = corners;
                assert_eq!(hierarchy.node(tree, node * 2), Some([q, r, midpoint]));
                assert_eq!(hierarchy.node(tree, node * 2 + 1), Some([r, p, midpoint]));
            }
        }
    }
}
