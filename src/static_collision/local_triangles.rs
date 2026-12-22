//! Geometry validation for the shared model-local collision capability.

use super::StaticCollisionMesh;
use crate::static_scene::map_axes;
use anyhow::{ensure, Result};

pub(super) fn validate_area([a, b, c]: [[f32; 3]; 3]) -> Result<()> {
    let [a, b, c] = [a, b, c].map(|p| p.map(f64::from));
    // Every product is exact. Edge subtraction could lose terms before the cross.
    let nonzero = [(1, 2), (2, 0), (0, 1)].into_iter().any(|(i, j)| {
        leading_component([
            a[i] * b[j],
            -a[j] * b[i],
            b[i] * c[j],
            -b[j] * c[i],
            c[i] * a[j],
            -c[j] * a[i],
        ]) != 0.
    });
    ensure!(nonzero, "collision degenerate local triangle");
    Ok(())
}

pub(super) fn validate_world_range(
    mesh: &StaticCollisionMesh,
    asset_matrix: [[f32; 4]; 4],
) -> Result<()> {
    let matrix = asset_matrix.map(|col| col.map(f64::from));
    // Both axes differ only by a signed permutation. Validating the exact
    // coordinate range in the asset frame certifies both frames.
    for primitive in &mesh.primitives {
        for &index in &primitive.indices {
            let [x, y, z] = map_axes(mesh.positions[index as usize]).map(f64::from);
            for axis in 0..3 {
                ensure!(
                    coordinate_in_range([
                        matrix[0][axis] * x,
                        matrix[1][axis] * y,
                        matrix[2][axis] * z,
                        matrix[3][axis],
                    ]),
                    "collision coordinate is outside the finite world bounds range"
                );
            }
        }
    }
    Ok(())
}

fn coordinate_in_range([a, b, c, translation]: [f64; 4]) -> bool {
    let mut lower = a;
    let mut upper = a;
    for term in [b, c, translation] {
        let (sum, remainder) = two_sum(lower, term);
        lower = if remainder < 0. { sum.next_down() } else { sum };
        let (sum, remainder) = two_sum(upper, term);
        upper = if remainder > 0. { sum.next_up() } else { sum };
    }
    // Near either endpoint the enclosure can extend beyond the exact value.
    let limit = f64::from(f32::MAX);
    (lower >= -limit || leading_component([a, b, c, translation, limit]) >= 0.)
        && (upper <= limit || leading_component([a, b, c, translation, -limit]) <= 0.)
}

fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let sum = a + b;
    let b_rounded = sum - a;
    (sum, (a - (sum - b_rounded)) + (b - b_rounded))
}

/// Keep every addition residual in a nonoverlapping expansion. The most
/// significant nonzero term determines the exact sign of the sum.
fn leading_component<const N: usize>(terms: [f64; N]) -> f64 {
    let mut expansion = [0.; N];
    let mut len = 0;
    for mut term in terms {
        let mut next = 0;
        for i in 0..len {
            let (sum, residual) = two_sum(term, expansion[i]);
            if residual != 0. {
                expansion[next] = residual;
                next += 1;
            }
            term = sum;
        }
        if term != 0. {
            expansion[next] = term;
            next += 1;
        }
        len = next;
    }
    expansion[..len].last().copied().unwrap_or(0.)
}
