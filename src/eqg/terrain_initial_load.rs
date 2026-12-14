//! Conditional initial-load geometry preparation over supplied q16 or q32 tile sets.
//!
//! The caller must establish complete membership and source decoding separately.
//! This CPU model uses conditional 53-bit/toward-zero arithmetic and fixed load
//! controls. It enables no resource resolver, GLB publication or query route.

use super::{
    terrain_hierarchy::{Q16Hierarchy, Q32Hierarchy, TerrainHierarchy},
    terrain_neighbors::TerrainNeighbors,
    terrain_preparation::{prepare_self, PreparationError, WorkingView},
    terrain_split_stage::SplitPreparationError,
};

/// Decoded 16-by-16-quad terrain tile.
pub type Q16TileInput = TileInput<16, 17>;
/// Decoded 32-by-32-quad terrain tile.
pub type Q32TileInput = TileInput<32, 33>;

/// Prepared 16-by-16-quad terrain tile.
pub type Q16PreparedTile = PreparedTile<16, 17, { Q16Hierarchy::NODE_END }>;
/// Prepared 32-by-32-quad terrain tile.
pub type Q32PreparedTile = PreparedTile<32, 33, { Q32Hierarchy::NODE_END }>;

/// Logical budgets for the existing q32 preparation entry point.
pub type Q32LoadLimits = TerrainLoadLimits;

/// One decoded input in source-grid XY coordinates. Input order is immaterial;
/// duplicate coordinate pairs are refused, including byte-identical duplicates.
#[derive(Clone)]
pub struct TileInput<const Q: usize, const SIDE: usize> {
    pub coordinate: [i32; 2],
    pub heights: [[f32; SIDE]; SIDE],
    pub flags: [[u8; Q]; Q],
}

/// Logical output budgets, excluding caller inputs, allocator overhead and RSS.
/// Triangle usage is charged from actual emissions before compact reservation,
/// after the current tile's bounded preparation and emission.
/// A triangle budget does not bound preparation work or skip the whole-set
/// working-copy/seam setup. Tile admission is checked before coordinates and
/// duplicates; these logical budgets are not a total-memory guarantee.
#[derive(Debug, Clone)]
pub struct TerrainLoadLimits {
    pub max_tiles: usize,
    pub max_triangles: usize,
}

impl Default for TerrainLoadLimits {
    fn default() -> Self {
        Self {
            max_tiles: 4096,
            max_triangles: 8_388_608,
        }
    }
}

/// Owned diagnostic snapshot after all geometry updates, before any optional
/// cache cleanup. Triangles retain each tile's own update-time emission order.
/// These arrays do not certify source coverage, finite geometry, valid surfaces,
/// render/collision equivalence or native arithmetic-control persistence.
#[derive(Debug)]
pub struct PreparedTile<const Q: usize, const SIDE: usize, const NODES: usize> {
    coordinate: [i32; 2],
    heights: [[f32; SIDE]; SIDE],
    flags: [[u8; Q]; Q],
    states: [[u8; NODES]; 2],
    prepared: u8,
    triangles: Vec<[u16; 3]>,
}

impl<const Q: usize, const SIDE: usize, const NODES: usize> PreparedTile<Q, SIDE, NODES> {
    pub fn coordinate(&self) -> [i32; 2] {
        self.coordinate
    }
    pub fn heights(&self) -> &[[f32; SIDE]; SIDE] {
        &self.heights
    }
    pub fn flags(&self) -> &[[u8; Q]; Q] {
        &self.flags
    }
    pub fn states(&self) -> &[[u8; NODES]; 2] {
        &self.states
    }
    pub fn prepared(&self) -> u8 {
        self.prepared
    }
    pub fn triangles(&self) -> &[[u16; 3]] {
        &self.triangles
    }

    fn view(&mut self) -> WorkingView<'_, Q, SIDE, NODES> {
        WorkingView {
            heights: &mut self.heights,
            flags: &mut self.flags,
            states: &mut self.states,
            prepared: &mut self.prepared,
            local_tolerance: 10.0,
            override_tolerance: 4294967296.0,
        }
    }
}

/// An explicit whole-operation refusal; input arrays are always unchanged.
#[derive(Debug, thiserror::Error)]
pub enum InitialLoadError {
    #[error("tile budget {limit} exceeded by {requested}")]
    TileLimit { requested: usize, limit: usize },
    #[error("unsupported diagnostic coordinate {coordinate:?}")]
    Coordinate { coordinate: [i32; 2] },
    #[error("duplicate coordinate {coordinate:?}")]
    Duplicate { coordinate: [i32; 2] },
    #[error("cannot allocate initial-load output")]
    Allocation(#[from] std::collections::TryReserveError),
    #[error("triangle budget {limit} exceeded by {requested} at {coordinate:?}")]
    TriangleLimit {
        coordinate: [i32; 2],
        requested: usize,
        limit: usize,
    },
    #[error("preparation failed during update {coordinate:?}; failing working context {context_coordinate:?}: {source}")]
    Preparation {
        /// Coordinate of the self update that requested preparation.
        coordinate: [i32; 2],
        /// Coordinate of the failing working view, not original sample provenance.
        /// Seam copies can transfer samples between views before preparation.
        /// Unknown or absent context indices are preserved as `None`, without
        /// substituting the update coordinate; `source` retains the raw context.
        context_coordinate: Option<[i32; 2]>,
        #[source]
        source: PreparationError,
    },
}

fn preparation_failure(
    coordinate: [i32; 2],
    contexts: [Option<[i32; 2]>; 4],
    source: PreparationError,
) -> InitialLoadError {
    let context = match source {
        PreparationError::Split(
            SplitPreparationError::Height { context, .. }
            | SplitPreparationError::Tolerance { context, .. },
        ) => context,
        PreparationError::Midpoint(_) => 0,
    };
    InitialLoadError::Preparation {
        coordinate,
        context_coordinate: contexts.get(context).copied().flatten(),
        source,
    }
}

/// Prepare the entire supplied set in signed ascending X, then Y order.
/// First create all fresh working views, then finish every seam copy, then
/// perform every shared-cache self update. East's first column replaces self's
/// last column before north's first row replaces self's last row. In particular,
/// the corner comes from north before north's own seam turn, not directly NE.
///
/// Sparse coordinates are permitted; absence means only absence from this set.
/// Unique full coordinate pairs determine identity, without scalar hash aliasing.
/// Each coordinate must be within -200000..=200000: a conservative diagnostic
/// admission bound covering neighbor arithmetic and ordinary extent sentinels,
/// not a claimed native input-validation rule. Duplicates need shared-object
/// history outside this model and are refused before working-cache allocation.
///
/// Global tolerance is fixed at 1, local at 10 and override at 2^32. Fresh
/// markers are zero; split storage is deterministically zeroed, including the
/// unused reserved slot whose native initial contents are unspecified. All
/// contexts share state through the ordered pass; they are not reset per self.
/// Existing lazy finite-used-input refusals apply. No extra geometry validation
/// or host FP-control change occurs. Atomic owned scratch and fallible output
/// reservations prevent publishing a partial result, including late failure.
/// Empty input returns an empty diagnostic, without establishing known-empty
/// source coverage. Source binding, quantization, units, complete membership and
/// common-basis conversion remain caller responsibilities.
pub fn prepare_initial_load_53rz(
    input: &[Q32TileInput],
    limits: &Q32LoadLimits,
) -> Result<Vec<Q32PreparedTile>, InitialLoadError> {
    prepare_initial_load::<32, 33, { Q32Hierarchy::NODE_END }, { 2 * (Q32Hierarchy::NODE_END - 1) }>(
        input, limits,
    )
}

/// Prepare a supplied q16 tile set under the same conditional controls and
/// whole-set ordering as [`prepare_initial_load_53rz`]. Output indices address
/// the tile's own 17-by-17 height grid. The caller owns source admission.
pub fn prepare_q16_initial_load_53rz(
    input: &[Q16TileInput],
    limits: &TerrainLoadLimits,
) -> Result<Vec<Q16PreparedTile>, InitialLoadError> {
    prepare_initial_load::<16, 17, { Q16Hierarchy::NODE_END }, { 2 * (Q16Hierarchy::NODE_END - 1) }>(
        input, limits,
    )
}

fn prepare_initial_load<
    const Q: usize,
    const SIDE: usize,
    const NODES: usize,
    const CAPACITY: usize,
>(
    input: &[TileInput<Q, SIDE>],
    limits: &TerrainLoadLimits,
) -> Result<Vec<PreparedTile<Q, SIDE, NODES>>, InitialLoadError> {
    if input.len() > limits.max_tiles {
        return Err(InitialLoadError::TileLimit {
            requested: input.len(),
            limit: limits.max_tiles,
        });
    }
    for tile in input {
        if tile
            .coordinate
            .iter()
            .any(|c| !(-200000..=200000).contains(c))
        {
            return Err(InitialLoadError::Coordinate {
                coordinate: tile.coordinate,
            });
        }
    }
    let mut order = Vec::new();
    order.try_reserve_exact(input.len())?;
    order.extend(0..input.len());
    order.sort_unstable_by_key(|&i| input[i].coordinate);
    for pair in order.windows(2) {
        if input[pair[0]].coordinate == input[pair[1]].coordinate {
            return Err(InitialLoadError::Duplicate {
                coordinate: input[pair[0]].coordinate,
            });
        }
    }
    let mut tiles = Vec::new();
    tiles.try_reserve_exact(input.len())?;
    for i in order {
        tiles.push(PreparedTile {
            coordinate: input[i].coordinate,
            heights: input[i].heights,
            flags: input[i].flags,
            states: [[0; NODES]; 2],
            prepared: 0,
            triangles: Vec::new(),
        });
    }
    if tiles.is_empty() {
        return Ok(tiles);
    }
    let find = |tiles: &[PreparedTile<Q, SIDE, NODES>], coordinate| {
        tiles
            .binary_search_by_key(&coordinate, |t| t.coordinate)
            .ok()
    };
    for i in 0..tiles.len() {
        let [x, y] = tiles[i].coordinate;
        if let Some(east) = find(&tiles, [x + 1, y]) {
            for row in 0..SIDE {
                tiles[i].heights[row][Q] = tiles[east].heights[row][0];
            }
        }
        if let Some(north) = find(&tiles, [x, y + 1]) {
            tiles[i].heights[Q] = tiles[north].heights[0];
        }
    }
    let hierarchy = TerrainHierarchy::<Q>::build()?;
    let topology = TerrainNeighbors::<Q>::build()?;
    let mut total = 0usize;
    for i in 0..tiles.len() {
        let coordinate = tiles[i].coordinate;
        let [x, y] = coordinate;
        let indices = [
            Some(i),
            find(&tiles, [x + 1, y]),
            find(&tiles, [x, y + 1]),
            find(&tiles, [x + 1, y + 1]),
        ];
        let context_coordinates = indices.map(|index| index.map(|index| tiles[index].coordinate));
        let mut ordered = std::array::from_fn::<_, 4, _>(|context| {
            (indices[context].unwrap_or(usize::MAX), context)
        });
        ordered.sort_unstable();
        let emission = {
            let mut views: [Option<WorkingView<'_, Q, SIDE, NODES>>; 4] =
                std::array::from_fn(|_| None);
            let mut remainder = tiles.as_mut_slice();
            let mut offset = 0;
            for (index, context) in ordered {
                if index == usize::MAX {
                    break;
                }
                let (_, tail) = remainder.split_at_mut(index - offset);
                let (tile, tail) = tail.split_first_mut().expect("present distinct tile");
                views[context] = Some(tile.view());
                remainder = tail;
                offset = index + 1;
            }
            let [mut self_view, east, north, northeast] = views;
            prepare_self::<Q, SIDE, NODES, CAPACITY>(
                &hierarchy,
                &topology,
                1.0,
                self_view.as_mut().expect("present self"),
                &mut [east, north, northeast],
            )
            .map_err(|source| preparation_failure(coordinate, context_coordinates, source))?
        };
        let count = emission.triangles().len();
        if count > limits.max_triangles.saturating_sub(total) {
            return Err(InitialLoadError::TriangleLimit {
                coordinate,
                requested: total.saturating_add(count),
                limit: limits.max_triangles,
            });
        }
        total += count;
        tiles[i].triangles.try_reserve_exact(count)?;
        tiles[i].triangles.extend_from_slice(emission.triangles());
    }
    Ok(tiles)
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use crate::eqg::{
        terrain_arithmetic::NonFiniteOperand, terrain_emission::MidpointError,
        terrain_split_stage::ToleranceField,
    };

    // Synthetic errors exercise mapping arms not selected by fixed load controls.
    #[test]
    fn phase_mapping_retains_source_and_never_invents_absent_contexts() {
        let contexts = [Some([4, 6]), Some([5, 6]), None, Some([5, 7])];
        for (source, expected) in [
            (
                PreparationError::Split(SplitPreparationError::Tolerance {
                    context: 3,
                    field: ToleranceField::Local,
                }),
                Some([5, 7]),
            ),
            (
                PreparationError::Midpoint(MidpointError {
                    tree: 1,
                    node: 11,
                    operand: NonFiniteOperand::SecondEndpoint,
                }),
                Some([4, 6]),
            ),
            (
                PreparationError::Split(SplitPreparationError::Tolerance {
                    context: 2,
                    field: ToleranceField::Override,
                }),
                None,
            ),
            (
                PreparationError::Split(SplitPreparationError::Height {
                    context: usize::MAX,
                    tree: 0,
                    node: 7,
                    operand: NonFiniteOperand::MidpointSample,
                }),
                None,
            ),
        ] {
            let InitialLoadError::Preparation {
                coordinate,
                context_coordinate,
                source: actual,
            } = preparation_failure([4, 6], contexts, source)
            else {
                panic!("expected preparation error")
            };
            assert_eq!(coordinate, [4, 6]);
            assert_eq!(context_coordinate, expected);
            assert_eq!(actual, source);
        }
    }
}
