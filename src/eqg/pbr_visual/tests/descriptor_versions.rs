use super::*;
use crate::eqg::lighting::{diagnose, Candidate};
use glam::{Mat4, Vec3};
use serde_json::json;

const VALID_WORDS: &[u32] = &[0x01234567, 0x89abcdef, 0x76543210];
const V1_PLACEMENTS: &[(u32, &[u32])] = &[(2, &[]), (u32::MAX, &[]), (0, &[])];
const V2_PLACEMENTS: &[(u32, &[u32])] = &[
    (u32::MAX, VALID_WORDS),
    (2, VALID_WORDS),
    (u32::MAX, &[]),
    (0, &[0xfedcba98]),
];

fn descriptor_with_placements(version: u32, placements: &[(u32, &[u32])]) -> Vec<u8> {
    let mut strings = Vec::new();
    let terrain = string(&mut strings, "terrain.ter");
    let object = string(&mut strings, "object.mod");
    let name = string(&mut strings, "instance");
    let mut bytes = b"EQGZ".to_vec();
    for n in [
        version,
        strings.len() as u32,
        4,
        placements.len() as u32,
        0,
        0,
    ] {
        word(&mut bytes, n);
    }
    bytes.extend(strings);
    for n in [terrain, object, object, u32::MAX] {
        word(&mut bytes, n);
    }
    for &(slot, words) in placements {
        word(&mut bytes, slot);
        word(&mut bytes, name);
        for f in [13.0f32, -7.0, 5.0, 0.37, -0.61, 0.83, 2.25] {
            word(&mut bytes, f.to_bits());
        }
        if version == 2 {
            word(&mut bytes, words.len() as u32);
            for &n in words {
                word(&mut bytes, n);
            }
        }
    }
    bytes
}

fn fixture(descriptor: &[u8], object: Vec<u8>, extras: Vec<(String, Vec<u8>)>) -> Fixture {
    let mut members = vec![
        (
            "terrain.ter".into(),
            model(FAMILIES[2].0, FAMILIES[2].1, true),
        ),
        ("object.mod".into(), object),
        ("Asymmetric.PNG".into(), png()),
        ("zone.zon".into(), descriptor.to_vec()),
    ];
    members.extend(extras);
    let f = Fixture::members(members);
    std::fs::write(&f.descriptor, descriptor).unwrap();
    f
}

fn object() -> Vec<u8> {
    model(FAMILIES[6].0, FAMILIES[6].1, false)
}

fn require_error<T: std::fmt::Debug>(result: Result<T>, needle: &str) {
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains(needle), "{needle:?} missing in {error:?}");
}

fn expected_world(point: [f32; 3]) -> [f64; 3] {
    let [mut x, mut y, mut z] = point.map(|v| f64::from(v) * 2.25);
    let (sx, cx) = f64::from(0.83f32).sin_cos();
    let (sy, cy) = f64::from(-0.61f32).sin_cos();
    let (sz, cz) = f64::from(0.37f32).sin_cos();
    (y, z) = (cx * y - sx * z, sx * y + cx * z);
    (x, z) = (cy * x + sy * z, -sy * x + cy * z);
    (x, y) = (cz * x - sz * y, sz * x + cz * y);
    [y - 7.0, x + 13.0, z + 5.0]
}

#[test]
fn v1_placement_zero_preserves_nonidentity_transform_slot_and_material_ordinal() {
    let mut model = object();
    let strings = u32::from_le_bytes(model[8..12].try_into().unwrap()) as usize;
    let material = 28 + strings;
    // The two table rows deliberately share the same declared id.
    let row = model[material..material + 28].to_vec();
    model.splice(material..material, row);
    model[12..16].copy_from_slice(&2u32.to_le_bytes());
    let visible_triangle_material = model.len() - 28;
    model[visible_triangle_material..visible_triangle_material + 4]
        .copy_from_slice(&1u32.to_le_bytes());

    let f = fixture(&descriptor_with_placements(1, V1_PLACEMENTS), model, vec![]);
    let r = f.load().unwrap();
    assert_eq!(r.source.model_slots, [Some(0), Some(1), Some(1), None]);
    assert_eq!(r.source.placements[0].model_index, Some(2));
    assert_eq!(r.source.meshes[1].vertices[0].color, Some(0x01020304));
    assert_eq!(
        r.source.meshes[1].vertices[0].uv1.unwrap()[0].to_bits(),
        0x7fc01234
    );
    assert_eq!(
        r.report.geometry.instance_sources,
        ["Terrain", "Placement(0)"]
    );
    assert_eq!(r.report.geometry.deduplicated_model_slots, 1);
    assert_eq!(r.report.geometry.output_indices, 6);
    let exclusions = &r.report.geometry.excluded_placements;
    assert_eq!(exclusions.len(), 2);
    assert_eq!(
        (exclusions[0].placement_index, exclusions[0].role.as_str()),
        (1, "Unassigned")
    );
    assert_eq!(
        (exclusions[1].placement_index, exclusions[1].role.as_str()),
        (2, "RepeatedTerrain")
    );
    assert_eq!(
        r.scene.instances[0].matrix,
        Mat4::IDENTITY.to_cols_array_2d()
    );
    assert_eq!(r.scene.instances.len(), 2);
    let i = &r.scene.instances[1];
    let m = &r.scene.meshes[i.mesh_index];
    assert_eq!(m.primitives[0].indices, [0, 2, 1]);
    assert!(m.primitives[0].colors.is_none());
    let used = &r.report.materials[2];
    assert!(!r.report.materials[1].used);
    assert_eq!(
        r.report.materials[1].source_declared_id,
        used.source_declared_id
    );
    assert!(used.used);
    assert_eq!(
        (used.source_mesh_index, used.source_material_ordinal),
        (1, 1)
    );
    assert_eq!(
        used.output_material_index,
        Some(m.primitives[0].material_index)
    );
    assert_eq!(
        r.scene.materials[m.primitives[0].material_index].alpha_mode,
        StaticAlphaMode::Mask {
            cutoff: 192. / 255.
        }
    );
    for (source, &point) in r.source.meshes[1].vertices.iter().zip(&m.positions) {
        let actual = Mat4::from_cols_array_2d(&i.matrix).transform_point3(Vec3::from_array(point));
        for (actual, expected) in actual
            .to_array()
            .into_iter()
            .zip(expected_world(source.position))
        {
            assert!(
                (f64::from(actual) - expected).abs() < 1e-5,
                "{actual} != {expected}"
            );
        }
    }
}

#[test]
fn v1_exclusions_and_unused_material_scope_keep_strict_geometry() {
    let unknown = model("Opaque_Unknown.fx", FAMILIES[6].1, false);
    for placements in [&[][..], &[(0, &[][..]), (u32::MAX, &[][..])][..]] {
        let f = fixture(
            &descriptor_with_placements(1, placements),
            unknown.clone(),
            vec![],
        );
        let r = f.load().unwrap();
        assert_eq!(r.report.geometry.instance_sources, ["Terrain"]);
        assert_eq!(r.scene.meshes.len(), 1);
        assert_eq!(
            r.report.geometry.excluded_placements.len(),
            placements.len()
        );
        assert!(!r.report.materials[1].used);
        assert_eq!(r.report.materials[1].shader, "Opaque_Unknown.fx");
    }

    let null_slot = descriptor_with_placements(1, &[(3, &[])]);
    require_error(
        fixture(&null_slot, object(), vec![]).load(),
        "placed model slot is null",
    );

    let mut bone_model = object();
    bone_model[24..28].copy_from_slice(&1u32.to_le_bytes());
    let unplaced = descriptor_with_placements(1, &[]);
    require_error(fixture(&unplaced, bone_model, vec![]).load(), "bone");

    let mut suffix = unplaced;
    suffix.push(42);
    require_error(
        fixture(&suffix, object(), vec![]).load(),
        "unresolved descriptor suffix",
    );

    let mut bad_transform = descriptor_with_placements(1, &[(2, &[])]);
    let scale = bad_transform.len() - 4;
    bad_transform[scale..].copy_from_slice(&0.0f32.to_le_bytes());
    require_error(
        fixture(&bad_transform, object(), vec![]).load(),
        "positive scale",
    );
}

#[test]
fn unsupported_descriptor_version_refuses_otherwise_valid_input() {
    for (version, placements) in [(1, V1_PLACEMENTS), (2, V2_PLACEMENTS)] {
        let mut descriptor = descriptor_with_placements(version, placements);
        assert_eq!(
            fixture(&descriptor, object(), vec![])
                .load()
                .unwrap()
                .source
                .version,
            version
        );
        descriptor[4..8].copy_from_slice(&3u32.to_le_bytes());
        assert!(fixture(&descriptor, object(), vec![]).load().is_err());
    }
}

#[test]
fn v1_required_object_zero_material_and_images_refuse() {
    let descriptor = descriptor_with_placements(1, V1_PLACEMENTS);
    let why = [
        (
            model("Opaque_Unknown.fx", FAMILIES[6].1, false),
            vec![],
            "unsupported required shader",
        ),
        (
            model(FAMILIES[6].0, &[("e_TextureDiffuse0", 0)], false),
            vec![],
            "wrong-kind material property",
        ),
        (
            model_with_images(FAMILIES[6].0, FAMILIES[6].1, false, |_| "object.png"),
            vec![],
            "missing archive member",
        ),
        (
            model_with_images(FAMILIES[6].0, FAMILIES[6].1, false, |_| "object.png"),
            vec![("object.png".into(), b"invalid image".to_vec())],
            "validate required image",
        ),
    ];
    for (object, extras, needle) in why {
        require_error(fixture(&descriptor, object, extras).load(), needle);
    }
}

#[test]
fn v1_reports_external_prelighting_uninspected_with_or_without_candidate_bytes() {
    let descriptor = descriptor_with_placements(1, V1_PLACEMENTS);
    let mut revisions = Vec::new();
    for extras in [
        vec![],
        vec![
            ("instance.lit".into(), b"arbitrary unparsed input".to_vec()),
            ("terrain.lit".into(), b"EQGP\xff".to_vec()),
        ],
    ] {
        let f = fixture(&descriptor, object(), extras);
        let archive = std::fs::read(&f.archive).unwrap();
        let r = f.load().unwrap();
        let output = serde_json::to_value(&r.report).unwrap();
        assert_eq!(
            output["source_lighting"],
            json!({
                "descriptor_version": 1,
                "handling": "external-not-inspected-unapplied",
            })
        );
        assert_eq!(output["lighting"], json!([]));
        assert!(!serde_json::to_string(&output).unwrap().contains(".lit"));
        assert_eq!(r.report.archive_blake3, hash(&archive));
        assert_eq!(r.source.version, 1);
        assert!(r
            .source
            .placements
            .iter()
            .all(|p| p.extension_data.is_empty()));
        assert_eq!(r.preserved_resources.len(), 1);
        assert_eq!(r.preserved_resources[0].bytes, png());
        std::fs::write(
            f._tmp.path().join("instance.lit"),
            b"outside selected inputs",
        )
        .unwrap();
        assert_eq!(
            r.report.conversion_revision,
            f.load().unwrap().report.conversion_revision
        );
        let renamed = f._tmp.path().join("renamed.zon");
        std::fs::write(&renamed, &descriptor).unwrap();
        let copied = f._tmp.path().join("copied.eqg");
        std::fs::write(&copied, &archive).unwrap();
        let selected = load_eqg_pbr_preview(
            &copied,
            DescriptorSource::Loose(&renamed),
            &EqgPbrLimits::default(),
        )
        .unwrap();
        assert_eq!(
            r.report.conversion_revision,
            selected.report.conversion_revision
        );
        assert_eq!(std::fs::read(&f.archive).unwrap(), archive);
        assert_eq!(std::fs::read(&f.descriptor).unwrap(), descriptor);
        revisions.push(r.report.conversion_revision);
    }
    assert_ne!(revisions[0], revisions[1]);
}

fn no_diagnostic_work() -> DiagnosticLimits {
    DiagnosticLimits {
        max_targets: 0,
        max_resources: 0,
        max_logical_records: 0,
        max_name_bytes: 0,
        max_input_bytes: 0,
        max_words: 0,
    }
}

#[test]
fn v1_exact_report_geometry_limits_and_zero_lighting_work() {
    let f = fixture(
        &descriptor_with_placements(1, V1_PLACEMENTS),
        object(),
        vec![],
    );
    let default = EqgPbrLimits::default();
    let r = f.load().unwrap();
    // Match the ordinary source counts and resource uses, with a real v2
    // metadata row in place of the last excluded v1 placement.
    let v2 = fixture(
        &descriptor_with_placements(2, &V2_PLACEMENTS[..V1_PLACEMENTS.len()]),
        object(),
        vec![],
    );
    let v2_preview = v2.load().unwrap();
    let budget = &r.report.budget;
    let v2_budget = &v2_preview.report.budget;
    assert_eq!(
        v2_budget.source_records,
        budget.source_records + 2 * VALID_WORDS.len()
    );
    assert_eq!(budget.report_records, v2_budget.report_records + 1);
    assert_eq!(
        budget.report_string_bytes,
        v2_budget.report_string_bytes + 32
    );
    let json_bytes = bounded_json(&r.report, default.max_report_json_bytes)
        .unwrap()
        .len();
    let load = |l: &EqgPbrLimits| {
        load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), l)
    };
    let mut exact = EqgPbrLimits {
        max_report_records: budget.report_records,
        max_total_name_bytes: budget.report_string_bytes,
        max_report_json_bytes: json_bytes,
        lighting: no_diagnostic_work(),
        ..default.clone()
    };
    exact.bridge.max_transform_visits = 6;
    assert_eq!(
        load(&exact).unwrap().report.conversion_revision,
        r.report.conversion_revision
    );
    for (l, needle) in [
        (
            EqgPbrLimits {
                max_report_records: budget.report_records - 1,
                ..exact.clone()
            },
            "report record",
        ),
        (
            EqgPbrLimits {
                max_total_name_bytes: budget.report_string_bytes - 1,
                ..exact.clone()
            },
            "resource projection string limit exceeded",
        ),
        (
            EqgPbrLimits {
                max_report_json_bytes: json_bytes - 1,
                ..exact.clone()
            },
            "report JSON byte limit",
        ),
    ] {
        require_error(load(&l), needle);
    }
    exact.bridge.max_transform_visits -= 1;
    require_error(load(&exact), "transform visit budget exceeded");
    let mut raised = default;
    raised.lighting.max_words += 1;
    for fixture in [&f, &v2] {
        let missing = fixture._tmp.path().join("missing.eqg");
        for archive in [&fixture.archive, &missing] {
            require_error(
                load_eqg_pbr_preview(
                    archive,
                    DescriptorSource::Loose(&fixture.descriptor),
                    &raised,
                ),
                "limit max_words exceeds implementation maximum",
            );
        }
    }
}

#[test]
fn v2_missing_or_mismatched_included_records_and_lighting_budget_still_refuse() {
    let absent = descriptor_with_placements(2, &[]);
    require_error(
        fixture(&absent, object(), vec![]).load(),
        "requires record zero",
    );
    for words in [&[][..], &[1, 2][..], &[1, 2, 3, 4][..]] {
        for index in [0, 1] {
            let mut placements = V2_PLACEMENTS.to_vec();
            placements[index].1 = words;
            let bad = descriptor_with_placements(2, &placements);
            require_error(
                fixture(&bad, object(), vec![]).load(),
                &format!("lighting record Some({index}) must be nonempty"),
            );
        }
    }
    let f = fixture(
        &descriptor_with_placements(2, V2_PLACEMENTS),
        object(),
        vec![],
    );
    let limits = EqgPbrLimits {
        lighting: no_diagnostic_work(),
        ..EqgPbrLimits::default()
    };
    require_error(
        load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), &limits),
        "target limit exceeded",
    );
    let r = f.load().unwrap();
    assert_eq!(
        r.report.geometry.instance_sources,
        ["Terrain", "Placement(1)"]
    );
    assert_eq!(r.report.lighting.len(), 4);
    let empty = &r.report.lighting[2];
    assert_eq!((empty.raw_byte_count, empty.word_count), (0, 0));
    assert_eq!(empty.blake3, hash(&[]));
    let nonempty = &r.report.lighting[3];
    assert_eq!((nonempty.raw_byte_count, nonempty.word_count), (4, 1));
    assert_eq!(nonempty.blake3, hash(&0xfedcba98u32.to_le_bytes()));
    assert!(serde_json::to_value(&r.report)
        .unwrap()
        .get("source_lighting")
        .is_none());
}

#[test]
fn inline_projection_rejects_v1_and_noninline_candidates() {
    let f = fixture(
        &descriptor_with_placements(1, V1_PLACEMENTS),
        object(),
        vec![],
    );
    let r = f.load().unwrap();
    let d = diagnose(&r.source, &[], &DiagnosticLimits::default()).unwrap();
    require_error(
        report::lighting_v2_inline(&d, &BTreeMap::new()),
        "requires descriptor v2",
    );

    std::fs::write(&f.descriptor, descriptor_with_placements(2, V2_PLACEMENTS)).unwrap();
    let r = f.load().unwrap();
    let mut d = diagnose(&r.source, &[], &DiagnosticLimits::default()).unwrap();
    d.targets[0].candidate = Candidate::UnsupportedMissingVersionTwoRecordZero;
    require_error(
        report::lighting_v2_inline(&d, &BTreeMap::new()),
        "requires an inline candidate",
    );
}
