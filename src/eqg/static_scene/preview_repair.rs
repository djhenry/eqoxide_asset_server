//! Repairs for the explicit visual preview. The original mesh is still the
//! source of material ordinals, lighting pool sizes, and all retained records.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum FaceEdit {
    Omit,
    Reconstruct([f32; 3]),
}

#[derive(Default)]
pub(in crate::eqg) struct RepairCounts {
    pub zero_area_faces_omitted: usize,
    pub missing_source_normals: usize,
    pub generated_normal_corners: usize,
}

#[derive(Default)]
pub(super) struct MeshRepair {
    pub counts: RepairCounts,
    faces: Vec<(usize, FaceEdit)>,
}

impl MeshRepair {
    pub fn face(&self, triangle: usize) -> Option<FaceEdit> {
        self.faces
            .binary_search_by_key(&triangle, |(index, _)| *index)
            .ok()
            .map(|index| self.faces[index].1)
    }

    pub fn vertex_count(&self, mesh: &ZoneMesh) -> usize {
        mesh.vertices.len() - self.counts.missing_source_normals
            + self.counts.generated_normal_corners
    }
}

pub(super) struct PreviewRepair<'a> {
    pub(super) source: &'a BinaryZoneScene,
    pub(super) meshes: Vec<MeshRepair>,
}

impl<'a> PreviewRepair<'a> {
    pub fn prepare(source: &'a BinaryZoneScene, limits: &BridgeLimits) -> Result<Self> {
        // Bound source traversal before allocating the repair plan. The final
        // bridge preflight accounts for projected output and resolved resources.
        let source_limits = BridgeLimits {
            max_output_bytes: usize::MAX,
            ..limits.clone()
        };
        preflight(
            source,
            &ResolvedZoneVisual::default(),
            &source_limits,
            &GeometryPolicy::Strict,
        )?;
        validate_source(source, true)?;
        let terrain = terrain_index(source)?;
        let mut used = vec![false; source.meshes.len()];
        used[terrain] = true;
        for (pi, placement) in source.placements.iter().enumerate() {
            if placement_role(source, pi, terrain)?.is_none() {
                let mesh = source.model_slots[placement.model_index.unwrap() as usize].unwrap();
                used[mesh] = true;
            }
        }

        let mut scratch_bytes = 0;
        let meshes = source
            .meshes
            .iter()
            .zip(used)
            .map(|(mesh, used)| {
                if !used {
                    return Ok(MeshRepair::default());
                }
                let mut repair = MeshRepair::default();
                repair.counts.missing_source_normals =
                    mesh.vertices.iter().filter(|v| v.normal == [0.; 3]).count();
                for (index, triangle) in mesh.triangles.iter().enumerate() {
                    if matches!(
                        surface::assess(
                            triangle.material_index,
                            mesh.materials.len(),
                            triangle.flags
                        )
                        .render_reference,
                        RenderReference::Sentinel
                    ) {
                        continue;
                    }
                    let vertices = triangle.vertex_indices.map(|i| &mesh.vertices[i as usize]);
                    let missing = vertices.iter().filter(|v| v.normal == [0.; 3]).count();
                    let cross = exact_face_cross(vertices.map(|v| v.position));
                    let edit = if cross == DVec3::ZERO {
                        repair.counts.zero_area_faces_omitted += 1;
                        FaceEdit::Omit
                    } else if missing != 0 {
                        repair.counts.generated_normal_corners += missing;
                        // Swapping X/Y reflects geometry, and the bridge then
                        // reverses the indices. The normal receives only the swap.
                        FaceEdit::Reconstruct(swap(cross.normalize().as_vec3().to_array()))
                    } else {
                        continue;
                    };
                    add(
                        &mut scratch_bytes,
                        1,
                        std::mem::size_of::<(usize, FaceEdit)>(),
                        limits.max_output_bytes,
                        "preview repair plan",
                    )?;
                    repair.faces.push((index, edit));
                }
                Ok(repair)
            })
            .collect::<Result<_>>()?;
        Ok(Self { source, meshes })
    }

    pub fn omits(&self, mesh: usize, triangle: usize) -> bool {
        matches!(self.meshes[mesh].face(triangle), Some(FaceEdit::Omit))
    }

    pub fn counts(&self, mesh: usize) -> &RepairCounts {
        &self.meshes[mesh].counts
    }
}

pub(in crate::eqg) fn exact_face_cross([a, b, c]: [[f32; 3]; 3]) -> DVec3 {
    let [a, b, c] = [a, b, c].map(|p| p.map(f64::from));
    let component = |i: usize, j: usize| {
        // Each product of two promoted binary32 coordinates is exactly
        // representable in f64. Summing the six terms as an expansion retains
        // every residual and distinguishes zero across the whole f32 range.
        exact_sum([
            a[i] * b[j],
            -a[j] * b[i],
            b[i] * c[j],
            -b[j] * c[i],
            c[i] * a[j],
            -c[j] * a[i],
        ])
    };
    DVec3::new(component(1, 2), component(2, 0), component(0, 1))
}

fn exact_sum(terms: [f64; 6]) -> f64 {
    let mut expansion = [0.; 6];
    let mut len = 0;
    for mut sum in terms {
        let mut next = 0;
        for index in 0..len {
            let previous = expansion[index];
            let rounded = sum + previous;
            let previous_high = rounded - sum;
            let error = (sum - (rounded - previous_high)) + (previous - previous_high);
            if error != 0. {
                expansion[next] = error;
                next += 1;
            }
            sum = rounded;
        }
        expansion[next] = sum;
        len = next + 1;
    }
    // The expansion has nonoverlapping components in increasing order of
    // magnitude. Its rounded sum preserves a nonzero sign for these products.
    expansion[..len].iter().sum()
}

#[derive(Default)]
pub(super) struct MeshVertices {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    remap: Option<VertexRemap>,
}

struct VertexRemap {
    output_index: Vec<u32>,
    source_index: Vec<usize>,
}

impl MeshVertices {
    pub fn new(mesh: &ZoneMesh, repair: Option<&MeshRepair>) -> Self {
        let Some(repair) = repair.filter(|r| r.counts.missing_source_normals != 0) else {
            return Self {
                positions: mesh.vertices.iter().map(|v| swap(v.position)).collect(),
                normals: mesh.vertices.iter().map(|v| swap(v.normal)).collect(),
                uvs: mesh.vertices.iter().map(|v| v.uv0).collect(),
                remap: None,
            };
        };
        let vertex_count = repair.vertex_count(mesh);
        let mut vertices = Self {
            positions: Vec::with_capacity(vertex_count),
            normals: Vec::with_capacity(vertex_count),
            uvs: Vec::with_capacity(vertex_count),
            remap: Some(VertexRemap {
                output_index: vec![u32::MAX; mesh.vertices.len()],
                source_index: Vec::with_capacity(vertex_count),
            }),
        };
        for (index, vertex) in mesh.vertices.iter().enumerate() {
            if vertex.normal != [0.; 3] {
                let output = vertices.push(mesh, index, swap(vertex.normal));
                vertices.remap.as_mut().unwrap().output_index[index] = output;
            }
        }
        vertices
    }

    fn push(&mut self, mesh: &ZoneMesh, index: usize, normal: [f32; 3]) -> u32 {
        // Final preflight has bounded every projected mesh to the u32 index range.
        let output = self.positions.len() as u32;
        let vertex = &mesh.vertices[index];
        self.positions.push(swap(vertex.position));
        self.normals.push(normal);
        self.uvs.push(vertex.uv0);
        self.remap.as_mut().unwrap().source_index.push(index);
        output
    }

    pub fn corner(&mut self, mesh: &ZoneMesh, index: u32, edit: Option<FaceEdit>) -> Result<u32> {
        let Some(remap) = &self.remap else {
            return Ok(index);
        };
        let output = remap.output_index[index as usize];
        if output != u32::MAX {
            return Ok(output);
        }
        let Some(FaceEdit::Reconstruct(normal)) = edit else {
            bail!("missing face normal for preview corner");
        };
        Ok(self.push(mesh, index as usize, normal))
    }

    pub fn colors(&self, mesh: &ZoneMesh, colors: ResolvedColors) -> Option<Vec<[f32; 4]>> {
        let alpha = |i: usize| {
            [
                1.,
                1.,
                1.,
                (mesh.vertices[i].color.unwrap() >> 24) as f32 / 255.,
            ]
        };
        match (colors, &self.remap) {
            (ResolvedColors::Unused, _) => None,
            (ResolvedColors::Rgba(colors), None) => Some(colors),
            (ResolvedColors::Rgba(colors), Some(r)) => {
                Some(r.source_index.iter().map(|&i| colors[i]).collect())
            }
            (ResolvedColors::MeshVertexAlpha, None) => {
                Some((0..mesh.vertices.len()).map(alpha).collect())
            }
            (ResolvedColors::MeshVertexAlpha, Some(r)) => {
                Some(r.source_index.iter().copied().map(alpha).collect())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_cross_retains_nonzero_area_when_widened_subtraction_loses_it() {
        let large = 2.0f32.powi(100);
        let positions = [[large, large, 0.], [0., 1., 0.], [1., 0., 0.]];
        let [a, b, c] = positions.map(|p| DVec3::from_array(p.map(f64::from)));
        assert_eq!((b - a).cross(c - a), DVec3::ZERO);
        assert_eq!(
            exact_face_cross(positions),
            DVec3::new(0., 0., 2. * f64::from(large))
        );
    }

    #[test]
    fn exact_cross_recognizes_distinct_collinear_binary32_positions() {
        let large = 2.0f32.powi(80);
        let small = 2.0f32.powi(26);
        let positions = [
            [large, 3. * large, 0.],
            [small, 3. * small, 0.],
            [2. * small, 6. * small, 0.],
        ];
        assert_eq!(exact_face_cross(positions), DVec3::ZERO);
    }
}
