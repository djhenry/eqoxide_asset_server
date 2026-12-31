use super::*;

const SHADER: &str = "Opaque_MPLBasic.fx";
const PROPERTIES: &[(&str, u32)] = &[("e_TextureDiffuse0", 2)];
const LIST: &[u8] =
    b"EQLOD\r\nLOD,OBJECT,100\r\nLOD,low_a,200\r\nLOD,low_b,500\r\nCOL,collision\r\n";
const REORDERED: &[u8] = b"EQLOD\nLOD,object,100\nLOD,low_b,200\nLOD,low_a,500\nCOL,collision\n";
const BASE: usize = 3;
const SUM: usize = BASE + 4 + 5;

fn model_pool(count: usize) -> Vec<u8> {
    let mut bytes = model(SHADER, PROPERTIES, false);
    let triangles = bytes.len() - 2 * 20;
    let vertex = bytes[triangles - 44..triangles].to_vec();
    bytes[16..20].copy_from_slice(&(count as u32).to_le_bytes());
    bytes.splice(
        triangles..triangles,
        std::iter::repeat_n(vertex, count - BASE).flatten(),
    );
    bytes
}

fn descriptor_counts(counts: [usize; 5]) -> Vec<u8> {
    let mut bytes = descriptor();
    let strings = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let mut at = 28 + strings + 4 * 4;
    for (index, count) in counts.into_iter().enumerate() {
        assert_eq!(&bytes[at + 36..at + 40], &3u32.to_le_bytes());
        bytes[at + 36..at + 40].copy_from_slice(&(count as u32).to_le_bytes());
        let words = (0..count)
            .flat_map(|word| (0xce00_0000 + index as u32 * 256 + word as u32).to_le_bytes());
        bytes.splice(at + 40..at + 52, words);
        at += 40 + count * 4;
    }
    bytes
}

fn fixture(list: Option<&[u8]>, counts: [usize; 5], extra: &[(&str, Vec<u8>)]) -> Fixture {
    let mut members = vec![
        ("terrain.ter".into(), model(SHADER, PROPERTIES, true)),
        ("object.mod".into(), model_pool(BASE)),
        ("LOW_A.MOD".into(), model_pool(4)),
        ("low_b.mod".into(), model_pool(5)),
        ("collision.mod".into(), model_pool(6)),
        ("Asymmetric.PNG".into(), png()),
    ];
    if let Some(bytes) = list {
        members.push(("OBJECT.LOD".into(), bytes.to_vec()));
    }
    for (name, bytes) in extra {
        if let Some(member) = members.iter_mut().find(|(existing, _)| existing == name) {
            member.1 = bytes.clone();
        } else {
            members.push((name.to_string(), bytes.clone()));
        }
    }
    let f = Fixture::members(members);
    std::fs::write(&f.descriptor, descriptor_counts(counts)).unwrap();
    f
}

fn placed_counts(first: usize, second: usize) -> [usize; 5] {
    [BASE, first, second, BASE, BASE]
}

fn load_with(fixture: &Fixture, limits: &EqgPbrLimits) -> anyhow::Result<ResolvedEqgPbrPreview> {
    load_eqg_pbr_preview(
        &fixture.archive,
        DescriptorSource::Loose(&fixture.descriptor),
        limits,
    )
}

fn glb(f: &Fixture, r: &ResolvedEqgPbrPreview) -> Vec<u8> {
    let output = f._tmp.path().join("preview.glb");
    crate::static_scene::write_static_visual_with_surface_profile(
        &r.scene,
        &r.recommended_material_policy,
        crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
        &"0".repeat(64),
        &output,
    )
    .unwrap();
    std::fs::read(output).unwrap()
}

#[test]
fn lod_package_selects_verified_base_candidates_and_refuses_authored_hulls() {
    use crate::eqg::scene_package::{
        bake_binary_eqg_scene_package_with_placements, BinaryPlacementSelection,
    };

    let mut object = model_pool(BASE);
    let first_flags = object.len() - 24;
    object[first_flags..first_flags + 4].fill(0);
    let base_only = b"EQLOD\nLOD,object,100\nLOD,low_a,200\nLOD,low_b,500\n";
    for (list, has_hull) in [(base_only.as_slice(), false), (LIST, true)] {
        let f = fixture(
            Some(list),
            placed_counts(SUM, SUM),
            &[("object.mod", object.clone())],
        );
        let visual = f.load().unwrap().report;
        let DescriptorIdentity::Loose { content_hash } = visual.descriptor else {
            panic!("expected the loose descriptor");
        };
        let selection = BinaryPlacementSelection {
            archive_blake3: visual.archive_blake3,
            descriptor_blake3: content_hash,
            placements: vec![1, 2],
        };
        let store = f._tmp.path().join("store");
        let result = bake_binary_eqg_scene_package_with_placements(
            &f.archive,
            DescriptorSource::Loose(&f.descriptor),
            "authored",
            &selection,
            &store,
        );
        if has_hull {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("authored EQLOD collision model"));
            assert!(!store.exists());
        } else {
            let report = result.unwrap().selected_placement_collision.unwrap();
            assert_eq!(report.work.expanded_triangles, 2);
            assert_eq!(
                report
                    .owners
                    .iter()
                    .filter_map(|owner| owner.instance_index)
                    .count(),
                2
            );
        }
    }
}

#[test]
fn lod_preview_validates_each_owner_and_keeps_base_geometry_and_raw_lighting() {
    let f = fixture(Some(LIST), placed_counts(SUM, SUM), &[]);
    let r = f
        .load()
        .expect("placed arrays equal the complete ordered EQLOD pools");
    let control = fixture(None, placed_counts(BASE, BASE), &[]);
    let base = control.load().unwrap();
    assert_eq!(r.source.meshes.len(), 2);
    assert_eq!(r.scene.meshes.len(), 2);
    assert_eq!(r.scene.instances.len(), 3);
    assert_eq!(glb(&f, &r), glb(&control, &base));
    assert_eq!(r.report.models.len(), base.report.models.len());
    assert_eq!(
        r.report.budget.report_records,
        base.report.budget.report_records + 7
    );
    let raw_resolved = || ResolvedZoneVisual {
        materials: base.scene.materials.clone(),
        textures: base.scene.textures.clone(),
        bindings: [((0, 0), 0), ((1, 0), 1)]
            .into_iter()
            .map(|(key, material_index)| {
                (
                    key,
                    MaterialBinding {
                        material_index,
                        colors: ResolvedColors::Unused,
                        secondary_uv: SecondaryUvUse::Unused,
                    },
                )
            })
            .collect(),
    };
    static_scene::build_static_scene_with_unapplied_v2_lighting(
        &base.source,
        raw_resolved(),
        &BridgeLimits::default(),
        &DiagnosticLimits::default(),
    )
    .unwrap();
    let error = static_scene::build_static_scene_with_unapplied_v2_lighting(
        &r.source,
        raw_resolved(),
        &BridgeLimits::default(),
        &DiagnosticLimits::default(),
    )
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("must be nonempty and match the current vertex pool"));
    let report = serde_json::to_value(&r.report).unwrap();
    let chains = report["lod_lighting"].as_array().unwrap();
    assert_eq!(
        chains.len(),
        1,
        "two owner records reuse one verified chain"
    );
    let chain = &chains[0];
    assert_eq!(chain["exact_name"], "OBJECT.LOD");
    assert_eq!(chain["blake3"], hash(LIST));
    assert_eq!(chain["combined_vertex_count"], SUM);
    let levels = chain["levels"].as_array().unwrap();
    let expected = [("object.mod", 3), ("LOW_A.MOD", 4), ("low_b.mod", 5)];
    assert_eq!(levels.len(), expected.len());
    for (level, (name, count)) in levels.iter().zip(expected) {
        assert_eq!(level["exact_name"], name);
        assert_eq!(level["vertex_count"], count);
        assert_eq!(level["blake3"], hash(&model_pool(count)));
    }
    let owners: Vec<_> = r
        .report
        .lighting
        .iter()
        .filter(|x| x.word_count == SUM)
        .collect();
    assert_eq!(owners.len(), 2);
    for owner in owners {
        let ordinal = owner.record_ordinal.unwrap();
        assert!(matches!(ordinal, 1 | 2));
        assert!(!owner.applied);
        assert_eq!(owner.current_pool_count, Some(BASE));
        assert_eq!(
            owner.blake3,
            hash(&r.source.placements[ordinal].extension_data)
        );
        assert_ne!(
            r.source.placements[1].extension_data,
            r.source.placements[2].extension_data
        );
        let serialized = serde_json::to_value(owner).unwrap();
        assert_eq!(serialized["lod_chain_index"], 0);
        assert!(owner.outcome.contains("MatchesVerifiedOrderedLodPools"));
    }

    let reordered = fixture(Some(REORDERED), placed_counts(SUM, SUM), &[]);
    let different = reordered.load().unwrap();
    let new_report = serde_json::to_value(&different.report).unwrap();
    let new_chain = &new_report["lod_lighting"][0];
    assert_eq!(new_chain["levels"][1]["exact_name"], "low_b.mod");
    assert_eq!(new_chain["combined_vertex_count"], SUM);
    assert_ne!(
        different.report.conversion_revision,
        r.report.conversion_revision
    );
    assert_eq!(glb(&reordered, &different), glb(&f, &r));
}

#[test]
fn lod_preview_rejects_wrong_count_collisions_and_unresolved_associations() {
    for (list, counts, diagnostic) in [
        (
            None,
            placed_counts(SUM, SUM),
            "lighting record Some(1) must be nonempty",
        ),
        (
            Some(LIST),
            placed_counts(SUM, SUM + 6),
            "lighting record Some(2)",
        ),
        (
            Some(LIST),
            placed_counts(SUM, 0),
            "lighting record Some(2) must be nonempty",
        ),
        (
            Some(b"EQLOD\nLOD,low_a,100\nLOD,OBJECT,200\nLOD,low_b,500\n".as_slice()),
            placed_counts(SUM, SUM),
            "first visual level",
        ),
        (
            Some(b"EQLOD\nLOD,OBJECT,100\nLOD,missing,200\n".as_slice()),
            placed_counts(SUM, SUM),
            "missing archive member",
        ),
    ] {
        let error = format!("{:#}", fixture(list, counts, &[]).load().unwrap_err());
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[test]
fn lod_preview_refuses_nonflat_or_malformed_dependency_rows() {
    for (list, diagnostic) in [
        (
            b"EQLOD\nLOD,object,100\nLOD,low_a,1e999\n".as_slice(),
            "LOD number",
        ),
        (b"EQLOD\nLOD,object,100\nLOD,low_a,20,1\n", "LOD number"),
        (b"EQLOD\nLOD,object,100\nunknown\n", "unknown EQLOD row"),
        (
            b"EQLOD\nLOD,object,100\nLOD,OBJECT,200\n",
            "duplicate EQLOD member",
        ),
        (
            b"EQLOD\nLOD,object,100\nLOD,low_a,200\nCOL,collision\nCOL,low_b\n",
            "collision",
        ),
    ] {
        let error = format!(
            "{:#}",
            fixture(Some(list), placed_counts(SUM, SUM), &[])
                .load()
                .unwrap_err()
        );
        assert!(error.contains(diagnostic), "{error}");
    }

    for (extra, diagnostic) in [
        (("low_a.lod", LIST.to_vec()), "nested EQLOD"),
        (("LOW_A.MOD", b"EQGM".to_vec()), "LOD dependency"),
        (
            ("collision.mod", b"EQGM".to_vec()),
            "excluded LOD collision dependency",
        ),
        (
            ("object.lod", LIST.to_vec()),
            "ambiguous ASCII-case-equivalent archive members",
        ),
    ] {
        let error = format!(
            "{:#}",
            fixture(Some(LIST), placed_counts(SUM, SUM), &[extra])
                .load()
                .unwrap_err()
        );
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[test]
fn lod_preview_projections_obey_the_existing_record_cap() {
    let f = fixture(Some(LIST), placed_counts(SUM, SUM), &[]);
    let resolved = f.load().unwrap();
    let exact = resolved.report.budget.report_records;
    let mut limits = EqgPbrLimits {
        max_report_records: exact,
        ..Default::default()
    };
    load_with(&f, &limits).unwrap();
    limits.max_report_records -= 1;
    let error = format!("{:#}", load_with(&f, &limits).unwrap_err());
    assert!(error.contains("report record limit"), "{error}");

    let source = &resolved.source;
    let diagnostic_bytes = source.string_table.len()
        + source
            .meshes
            .iter()
            .map(|mesh| mesh.string_table.len())
            .sum::<usize>()
        + source
            .placements
            .iter()
            .map(|p| p.extension_data.len())
            .sum::<usize>();
    let dependencies_bytes = LIST.len()
        + [3, 4, 5, 6]
            .into_iter()
            .map(|n| model_pool(n).len())
            .sum::<usize>();
    let mut limits = EqgPbrLimits::default();
    limits.lighting.max_input_bytes = diagnostic_bytes + dependencies_bytes;
    limits.lighting.max_resources = 5;
    load_with(&f, &limits).unwrap();
    limits.lighting.max_resources -= 1;
    let error = format!("{:#}", load_with(&f, &limits).unwrap_err());
    assert!(error.contains("LOD dependency resource limit"), "{error}");
    limits.lighting.max_resources += 1;
    limits.lighting.max_input_bytes -= 1;
    let error = format!("{:#}", load_with(&f, &limits).unwrap_err());
    assert!(error.contains("LOD dependency input byte limit"), "{error}");
}

#[test]
fn lod_list_is_uninterpreted_for_exact_base_pool_and_raw_inventory() {
    let f = fixture(
        Some(b"garbage EQLOD".as_slice()),
        placed_counts(BASE, BASE),
        &[],
    );
    let r = f.load().unwrap();
    assert!(serde_json::to_value(&r.report)
        .unwrap()
        .get("lod_lighting")
        .is_none());
    assert_eq!(inventory(&f).readiness, "not-evaluated");
    assert!(r.report.lighting.iter().all(|row| serde_json::to_value(row)
        .unwrap()
        .get("lod_chain_index")
        .is_none()));
}

#[test]
fn record_zero_cannot_opt_into_lod_count_admission() {
    let f = fixture(
        Some(LIST),
        [SUM, SUM, SUM, BASE, BASE],
        &[("terrain.lod", LIST.to_vec())],
    );
    let error = format!("{:#}", f.load().unwrap_err());
    assert!(
        error.contains("lighting record Some(0) must be nonempty"),
        "{error}"
    );
}
