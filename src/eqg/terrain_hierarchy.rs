//! Integer topology for 16-by-16 and 32-by-32-quad terrain tiles.
//!
//! This constructs ordered triangle corners only. It does not admit source
//! dimensions, compute refinement or neighbor links, prepare heights, emit a
//! surface, or establish rendering/collision equivalence.

use std::collections::TryReserveError;

/// Ordered P, Q, R corners in the source tile's integer XY grid, before any
/// world-unit scaling, placement or output-basis conversion. With X drawn right
/// and Y drawn up, P/Q/R have clockwise winding (negative signed doubled area);
/// output-basis conversion may change that winding.
pub type GridTriangle = [[u16; 2]; 3];

/// Ordered triangle trees for a 16-by-16-quad tile.
pub type Q16Hierarchy = TerrainHierarchy<16>;

/// Ordered triangle trees for a 32-by-32-quad tile.
pub type Q32Hierarchy = TerrainHierarchy<32>;

/// Two immutable binary triangle trees for a tile with `Q` quads per edge.
///
/// Tree 0 starts at `(0,Q), (Q,0), (0,0)` and tree 1 at
/// `(Q,0), (0,Q), (Q,Q)`. Node identifiers start at 1. For parent `k`,
/// child `2*k` has corners `(Q,R,M)` and child `2*k+1` has `(R,P,M)`
/// in the parent triangle's corner labels, with `M` the exact midpoint of
/// its P/Q edge. Each tree has `2*Q*Q - 1` records and `Q*Q` leaves.
/// The two trees' leaves partition every quad, with two triangles per quad.
///
/// Constructors exist for 16 and 32 quads per edge. The source reader
/// chooses a template after validating the input dimension. A caller can
/// share the immutable template across all tiles of the same dimension.
pub struct TerrainHierarchy<const Q: usize> {
    trees: [Vec<GridTriangle>; 2],
}

impl TerrainHierarchy<16> {
    /// Construct both trees with fallible allocation for 1022 node records.
    pub fn try_new() -> Result<Self, TryReserveError> {
        Self::build()
    }
}

impl TerrainHierarchy<32> {
    /// Construct both trees with fallible allocation for 4094 node records.
    pub fn try_new() -> Result<Self, TryReserveError> {
        Self::build()
    }
}

impl<const Q: usize> TerrainHierarchy<Q> {
    pub const QUADS_PER_EDGE: u16 = Q as u16;
    /// First leaf identifier in either tree. Earlier valid identifiers are
    /// internal nodes and cannot be used for leaf-quad lookup.
    pub const FIRST_LEAF: usize = Q * Q;
    /// Exclusive upper bound of valid node identifiers in either tree.
    pub const NODE_END: usize = Self::FIRST_LEAF * 2;

    pub(super) fn build() -> Result<Self, TryReserveError> {
        let mut trees = [Vec::new(), Vec::new()];
        for tree in &mut trees {
            tree.try_reserve_exact(Self::NODE_END - 1)?;
        }
        let edge = Self::QUADS_PER_EDGE;
        trees[0].push([[0, edge], [edge, 0], [0, 0]]);
        trees[1].push([[edge, 0], [0, edge], [edge, edge]]);
        for tree in &mut trees {
            for parent in 1..Self::FIRST_LEAF {
                let [p, q, r] = tree[parent - 1];
                // Both grids have even internal-edge sums up to 64.
                // The midpoint is exact and the sum fits in u16.
                debug_assert_eq!((p[0] + q[0]) % 2, 0);
                debug_assert_eq!((p[1] + q[1]) % 2, 0);
                let midpoint = [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
                tree.push([q, r, midpoint]);
                tree.push([r, p, midpoint]);
            }
        }
        Ok(Self { trees })
    }

    /// Return ordered corners for tree 0 or 1 and node identifiers in
    /// `1..NODE_END`.
    /// Invalid tree/node identifiers return `None`, including zero.
    pub fn node(&self, tree: usize, node: usize) -> Option<GridTriangle> {
        self.trees.get(tree)?.get(node.checked_sub(1)?).copied()
    }

    /// Return the source-grid quad of a leaf, using the minimum X/Y of its P/Q
    /// edge. Internal nodes and all invalid identifiers return `None`.
    pub fn leaf_quad(&self, tree: usize, node: usize) -> Option<[u16; 2]> {
        if !(Self::FIRST_LEAF..Self::NODE_END).contains(&node) {
            return None;
        }
        let [p, q, _] = self.node(tree, node)?;
        Some([p[0].min(q[0]), p[1].min(q[1])])
    }
}
