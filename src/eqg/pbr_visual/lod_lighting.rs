//! Verify optional ordered visual-pool counts while preserving all lighting unapplied.
use super::*;
use crate::eqg::lighting::{
    CountComparison, DiagnosticUsage, LightingDiagnostics, TargetKind, TargetOutcome,
};
use libeq_eqg::{lod, mesh};
use report::{BudgetReport, LodLightingChain, LodLightingLevel, LodMemberIdentity};

#[derive(Default)]
pub(super) struct VerifiedLodLighting {
    pub owners: BTreeMap<usize, usize>,
    pub chains: Vec<LodLightingChain>,
}

pub(super) fn verify(
    source: &BinaryZoneScene,
    diagnostics: &LightingDiagnostics<'_>,
    archive: &mut archive::Archive,
    limits: &EqgPbrLimits,
    report_budget: &mut BudgetReport,
    usage: DiagnosticUsage,
) -> Result<VerifiedLodLighting> {
    let mut dependencies = Dependencies {
        archive,
        limits,
        report_budget,
        usage,
        // The bridge has already checked these source totals before this verifier.
        vertices: source.meshes.iter().map(|mesh| mesh.vertices.len()).sum(),
        indices: source
            .meshes
            .iter()
            .map(|mesh| mesh.triangles.len() * 3)
            .sum(),
    };
    let mut result = VerifiedLodLighting::default();
    let mut by_mesh = BTreeMap::<usize, usize>::new();
    for target in &diagnostics.targets {
        let TargetOutcome::Words {
            count,
            comparison: CountComparison::DiffersFromCurrentPool,
        } = target.outcome
        else {
            static_scene::require_current_lighting_pool(target)?;
            continue;
        };
        let owner = target.placement_ordinal.context("missing lighting owner")?;
        let mesh_index = target.target_mesh_index.context("missing lighting mesh")?;
        let base = source
            .meshes
            .get(mesh_index)
            .context("invalid lighting mesh")?;
        if target.kind != TargetKind::Placement || count <= base.vertices.len() {
            static_scene::require_current_lighting_pool(target)?;
        }
        let chain_index = if let Some(&index) = by_mesh.get(&mesh_index) {
            index
        } else {
            let stem = model_stem(&base.source_name, limits)?;
            let requested = format!("{stem}.lod");
            if !dependencies
                .archive
                .members
                .contains_key(&requested.to_ascii_lowercase())
            {
                static_scene::require_current_lighting_pool(target)?;
            }
            let chain = dependencies
                .chain(
                    &requested,
                    mesh_index,
                    &base.source_name,
                    base.vertices.len(),
                )
                .with_context(|| format!("validate EQLOD lighting for record {owner}"))?;
            let index = result.chains.len();
            result.chains.push(chain);
            by_mesh.insert(mesh_index, index);
            index
        };
        let chain = &result.chains[chain_index];
        ensure!(
            count == chain.combined_vertex_count,
            "lighting record Some({owner}) has {count} words, expected ordered EQLOD pool sum {}",
            chain.combined_vertex_count
        );
        // The inline report row and this owner both remain distinct even for repeated placements.
        charge(
            &mut dependencies.report_budget.report_records,
            1,
            limits.max_report_records,
            "LOD owner report record",
        )?;
        charge(
            &mut dependencies.report_budget.report_string_bytes,
            64,
            limits.max_total_name_bytes,
            "LOD owner report string",
        )?;
        result.owners.insert(owner, chain_index);
    }
    Ok(result)
}

struct Dependencies<'a> {
    archive: &'a mut archive::Archive,
    limits: &'a EqgPbrLimits,
    report_budget: &'a mut BudgetReport,
    usage: DiagnosticUsage,
    vertices: usize,
    indices: usize,
}

impl Dependencies<'_> {
    fn chain(
        &mut self,
        requested: &str,
        mesh_index: usize,
        base: &str,
        base_count: usize,
    ) -> Result<LodLightingChain> {
        let (exact_name, size) = self.archive.exact(requested, self.limits.max_name_bytes)?;
        let bytes = self.read(&exact_name, size)?;
        let list = lod::parse(&bytes)?;
        let mut seen = BTreeSet::new();
        let mut levels = Vec::new();
        let mut excluded_collision = None;
        let mut combined_vertex_count = 0usize;
        for row in list.records() {
            match row.kind {
                lod::RecordKind::Level { model, raw_number } => {
                    lod::parse_number(raw_number).with_context(|| {
                        format!("invalid LOD number on row {}", row.line_number)
                    })?;
                    let stem = row_stem(model, self.limits)?;
                    let (name, size) = self
                        .archive
                        .exact(&format!("{stem}.mod"), self.limits.max_name_bytes)?;
                    ensure!(!seen.contains(&name), "duplicate EQLOD member {name:?}");
                    if levels.is_empty() {
                        ensure!(
                            name == base,
                            "first visual level must resolve to the selected base model"
                        );
                    } else {
                        ensure!(
                            !self
                                .archive
                                .members
                                .contains_key(&format!("{stem}.lod").to_ascii_lowercase()),
                            "nested EQLOD dependency {name:?}"
                        );
                    }
                    let content = self.read(&name, size)?;
                    let vertex_count = self
                        .model_count(&content)
                        .with_context(|| format!("validate LOD dependency {name:?}"))?;
                    if levels.is_empty() {
                        ensure!(
                            vertex_count == base_count,
                            "first visual level differs from the current base pool"
                        );
                    }
                    combined_vertex_count = combined_vertex_count
                        .checked_add(vertex_count)
                        .context("ordered EQLOD visual pool sum overflow")?;
                    seen.insert(name.clone());
                    levels.push(LodLightingLevel {
                        exact_name: name,
                        blake3: hash(&content),
                        vertex_count,
                    });
                }
                lod::RecordKind::Collision { model } => {
                    ensure!(
                        excluded_collision.is_none(),
                        "multiple EQLOD collision rows"
                    );
                    let stem = row_stem(model, self.limits)?;
                    let (name, size) = self
                        .archive
                        .exact(&format!("{stem}.mod"), self.limits.max_name_bytes)?;
                    ensure!(!seen.contains(&name), "duplicate EQLOD member {name:?}");
                    // Bind the structurally verified collision model as an excluded
                    // dependency. Its vertices do not contribute to the visual sum.
                    let content = self.read(&name, size)?;
                    self.model_count(&content).with_context(|| {
                        format!("validate excluded LOD collision dependency {name:?}")
                    })?;
                    seen.insert(name.clone());
                    excluded_collision = Some(LodMemberIdentity {
                        exact_name: name,
                        blake3: hash(&content),
                    });
                }
                lod::RecordKind::Unknown => bail!("unknown EQLOD row {}", row.line_number),
            }
        }
        ensure!(
            levels.len() >= 2,
            "EQLOD requires a base and at least one lower visual level"
        );
        Ok(LodLightingChain {
            source_mesh_index: mesh_index,
            exact_name,
            blake3: hash(&bytes),
            combined_vertex_count,
            levels,
            excluded_collision,
        })
    }

    fn read(&mut self, name: &str, size: usize) -> Result<Vec<u8>> {
        charge(
            &mut self.usage.resources,
            1,
            self.limits.lighting.max_resources,
            "LOD dependency resource",
        )?;
        charge(
            &mut self.usage.input_bytes,
            size,
            self.limits.lighting.max_input_bytes,
            "LOD dependency input byte",
        )?;
        let copied_names = name
            .len()
            .checked_mul(4)
            .context("LOD dependency name size overflow")?;
        charge(
            &mut self.usage.name_bytes,
            copied_names,
            self.limits.lighting.max_name_bytes,
            "LOD dependency name",
        )?;
        charge(
            &mut self.usage.records,
            1,
            self.limits.lighting.max_logical_records,
            "LOD dependency logical record",
        )?;
        charge(
            &mut self.report_budget.report_records,
            1,
            self.limits.max_report_records,
            "LOD dependency report record",
        )?;
        let printed_names = copied_names
            .checked_add(64)
            .context("LOD dependency report string size overflow")?;
        charge(
            &mut self.report_budget.report_string_bytes,
            printed_names,
            self.limits.max_total_name_bytes,
            "LOD dependency report string",
        )?;
        self.archive.read(name, self.limits.max_member_bytes)
    }

    fn model_count(&mut self, bytes: &[u8]) -> Result<usize> {
        let header = bytes.get(..28).context("truncated EQGM v3 header")?;
        let word = |at| u32::from_le_bytes(header[at..at + 4].try_into().unwrap()) as usize;
        ensure!(
            header.starts_with(b"EQGM") && word(4) == 3 && word(24) == 0,
            "LOD visual levels require EQGM v3 without bones"
        );
        let (vertices, triangles) = (word(16), word(20));
        ensure!(vertices > 0, "empty LOD vertex pool");
        charge(
            &mut self.vertices,
            vertices,
            self.limits.bridge.max_vertices,
            "LOD vertex count",
        )?;
        charge(
            &mut self.indices,
            triangles
                .checked_mul(3)
                .context("LOD index count overflow")?,
            self.limits.bridge.max_indices,
            "LOD index count",
        )?;
        // Each libeq owned record consumes at least 12 bytes of source payload.
        // Reserve a conservative bound before its parser allocates any model vectors.
        charge(
            &mut self.usage.records,
            bytes.len() / 12,
            self.limits.lighting.max_logical_records,
            "LOD geometry logical record",
        )?;
        let model = mesh::parse(bytes)?;
        ensure!(
            model.trailing_data.is_empty(),
            "unresolved LOD model suffix"
        );
        ensure!(
            model.vertices.len() == vertices,
            "LOD vertex count mismatch"
        );
        for vertex in &model.vertices {
            ensure!(
                vertex
                    .position
                    .iter()
                    .chain(&vertex.normal)
                    .chain(&vertex.uv0)
                    .all(|x| x.is_finite()),
                "nonfinite LOD source geometry"
            );
        }
        ensure!(
            model.triangles.iter().all(|t| {
                super::super::surface::assess(t.material_index, model.materials.len(), t.flags)
                    .render_reference
                    != super::super::surface::RenderReference::OutOfRange
            }),
            "LOD material table ordinal out of range"
        );
        Ok(vertices)
    }
}

fn model_stem<'a>(name: &'a str, limits: &EqgPbrLimits) -> Result<&'a str> {
    let (stem, ext) = name
        .rsplit_once('.')
        .context("missing base model extension for EQLOD")?;
    ensure!(
        ext.eq_ignore_ascii_case("mod"),
        "EQLOD base requires a .mod member"
    );
    archive::safe_name(stem, limits.max_name_bytes)?;
    Ok(stem)
}

fn row_stem<'a>(bytes: &'a [u8], limits: &EqgPbrLimits) -> Result<&'a str> {
    let name = std::str::from_utf8(bytes).context("non-UTF-8 EQLOD member stem")?;
    archive::safe_name(name, limits.max_name_bytes)?;
    ensure!(
        !name.contains(',') && name == name.trim(),
        "invalid EQLOD member stem"
    );
    Ok(name)
}
