use super::*;

fn fixture(terrain_shader: &str, object_shader: &str, unused: usize) -> Fixture {
    let props = &[("e_TextureDiffuse0", 2)];
    let mut object = model(object_shader, props, false);
    let strings = u32::from_le_bytes(object[8..12].try_into().unwrap()) as usize;
    let material = 28 + strings;
    let row: [u8; 28] = object[material..material + 28].try_into().unwrap();
    let extra = (0..unused).flat_map(|i| {
        let mut row = row;
        if i % 2 == 1 {
            row[20..24].copy_from_slice(&3u32.to_le_bytes());
            row[24..28].copy_from_slice(&(0x7fc00000 | i as u32).to_le_bytes());
        }
        row
    });
    object.splice(material + 28..material + 28, extra);
    object[12..16].copy_from_slice(&(1 + unused as u32).to_le_bytes());
    Fixture::members(vec![
        ("terrain.ter".into(), model(terrain_shader, props, true)),
        ("object.mod".into(), object),
        ("Asymmetric.PNG".into(), png()),
    ])
}

fn inspect(fixture: &Fixture, limits: &EqgPbrLimits) -> Result<EqgPbrMaterialInventory> {
    inspect_eqg_pbr_materials(
        &fixture.archive,
        DescriptorSource::Loose(&fixture.descriptor),
        limits,
    )
}

#[test]
fn preview_and_inventory_retain_many_unused_rows_under_default_budget() {
    const UNUSED: usize = 4096;
    let f = fixture("Opaque_MPLBasic.fx", "Opaque_MPLBasic.fx", UNUSED);
    let inventory = inspect(&f, &EqgPbrLimits::default()).unwrap();
    assert_eq!(inventory.materials.len(), 2 + UNUSED);
    assert_eq!(inventory.required_materials, 2);
    assert_eq!(inventory.unsupported_required_materials, 0);
    assert_eq!(inventory.readiness, "not-evaluated");
    let selected = &inventory.materials[1];
    for (i, row) in inventory.materials[2..].iter().enumerate() {
        assert_eq!(row.source_mesh_index, 1);
        assert_eq!(row.source_material_ordinal, i + 1);
        assert_eq!(row.source_declared_id, selected.source_declared_id);
        assert_eq!(row.raw_name_offset, selected.raw_name_offset);
        assert_eq!(row.raw_shader_offset, selected.raw_shader_offset);
        assert_eq!(row.shader, selected.shader);
        assert!(!row.required);
        assert_eq!(
            serde_json::to_value(&row.schema).unwrap()["status"],
            "uninterpreted-unused"
        );
        let [p] = row.properties.as_slice() else {
            panic!("expected one retained property")
        };
        assert_eq!(p.raw_name_offset, selected.properties[0].raw_name_offset);
        assert_eq!(p.name, "e_TextureDiffuse0");
        assert!(p.archive_lookup.is_none());
        if i % 2 == 0 {
            assert_eq!(p.kind, 2);
            assert_eq!(p.value_word, selected.properties[0].value_word);
            assert_eq!(p.string_value.as_deref(), Some("Asymmetric.PNG"));
        } else {
            assert_eq!(p.kind, 3);
            assert_eq!(p.value_word, 0x7fc00000 | i as u32);
            assert_eq!(p.string_value, None);
        }
    }
    let preview = f.load().unwrap();
    assert_eq!(preview.report.geometry.used_materials, 2);
    assert_eq!(preview.report.materials.len(), 2 + UNUSED);
    assert_eq!(preview.scene.materials.len(), 2);
    assert_eq!(preview.scene.instances.len(), 3);
    for (row, source) in preview.report.materials.iter().zip(&inventory.materials) {
        assert_eq!(row.source_mesh_index, source.source_mesh_index);
        assert_eq!(row.source_material_ordinal, source.source_material_ordinal);
        assert_eq!(row.source_declared_id, source.source_declared_id);
        assert_eq!(row.raw_name_offset, source.raw_name_offset);
        assert_eq!(row.raw_shader_offset, source.raw_shader_offset);
        assert_eq!(row.used, source.required);
        assert_eq!(row.properties.len(), 1);
        let (projected, raw) = (&row.properties[0], &source.properties[0]);
        assert_eq!(projected.raw_name_offset, raw.raw_name_offset);
        assert_eq!(projected.name, raw.name);
        assert_eq!(projected.kind, raw.kind);
        assert_eq!(projected.value_word, raw.value_word);
        if !row.used {
            assert!(row.decisions.is_empty());
            assert!(projected.resource_index.is_none());
        }
    }
}

#[test]
fn both_paths_still_charge_ordinary_rows_and_literal_strings_for_unused_materials() {
    let clean = fixture("Opaque_MPLBasic.fx", "Opaque_MPLBasic.fx", 0);
    let with_unused = fixture("Opaque_MPLBasic.fx", "Opaque_MPLBasic.fx", 2);
    let before = inventory(&clean);
    let after = inventory(&with_unused);
    let preview_before = clean.load().unwrap();
    let preview_after = with_unused.load().unwrap();
    // Each added material has one property. Only the kind-2 property also
    // contributes its referenced source string.
    let material_text = "material".len() + "Opaque_MPLBasic.fx".len() + "e_TextureDiffuse0".len();
    let literal_bytes = 3 * (material_text * 2 + "Asymmetric.PNG".len());
    assert_eq!(
        after.budget.source_records - before.budget.source_records,
        4
    );
    assert_eq!(
        after.budget.report_records - before.budget.report_records,
        4
    );
    assert_eq!(
        after.budget.report_string_bytes - before.budget.report_string_bytes,
        literal_bytes
    );
    assert_eq!(
        preview_after.report.budget.report_records - preview_before.report.budget.report_records,
        4
    );
    assert_eq!(
        preview_after.report.budget.report_string_bytes
            - preview_before.report.budget.report_string_bytes,
        literal_bytes
    );
}

#[test]
fn preview_preflights_decision_reserves_for_every_used_material() {
    let f = fixture("Unknown.fx", "Opaque_MPLBasic.fx", 2);
    let selector = DescriptorSource::Loose(&f.descriptor);
    let source = load_binary_zone(&f.archive, selector).unwrap();
    let defaults = EqgPbrLimits::default();
    let ordinary = source_budget(&source, &defaults).unwrap();
    let exact = EqgPbrLimits {
        max_report_records: ordinary.report_records + 2 * 8,
        max_total_name_bytes: ordinary.report_string_bytes + 2 * 1024,
        ..defaults
    };
    let load = |l: &EqgPbrLimits| {
        load_eqg_pbr_preview(&f.archive, selector, l)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(load(&exact), "unsupported required shader \"Unknown.fx\"");
    assert_eq!(
        load(&EqgPbrLimits {
            max_report_records: exact.max_report_records - 1,
            ..exact.clone()
        }),
        "material projection record limit exceeded"
    );
    assert_eq!(
        load(&EqgPbrLimits {
            max_total_name_bytes: exact.max_total_name_bytes - 1,
            ..exact.clone()
        }),
        "material projection string limit exceeded"
    );
}

#[test]
fn inventory_exact_limits_charge_lookup_and_diagnostic_bytes() {
    for (terrain_shader, object_shader, string_limit) in [
        (
            "Unknown.fx",
            "Opaque_MPLBasic.fx",
            "inventory lookup string limit exceeded",
        ),
        (
            "Opaque_MPLBasic.fx",
            "Unknown.fx",
            "inventory diagnostic string limit exceeded",
        ),
    ] {
        let f = fixture(terrain_shader, object_shader, 0);
        let r = inventory(&f);
        assert_eq!(r.unsupported_required_materials, 1);
        let exact = EqgPbrLimits {
            max_source_records: r.budget.source_records,
            max_report_records: r.budget.report_records,
            max_total_name_bytes: r.budget.report_string_bytes,
            max_report_json_bytes: bounded_json(&r, usize::MAX).unwrap().len(),
            ..Default::default()
        };
        assert_eq!(
            inspect(&f, &exact).unwrap().inventory_revision,
            r.inventory_revision
        );
        macro_rules! one_below {
            ($field:ident, $message:expr) => {{
                let l = EqgPbrLimits {
                    $field: exact.$field - 1,
                    ..exact.clone()
                };
                let err = format!("{:#}", inspect(&f, &l).unwrap_err());
                assert!(err.contains($message), "{err}");
            }};
        }
        one_below!(max_source_records, "source record limit exceeded");
        one_below!(max_report_records, "inventory lookup record limit exceeded");
        one_below!(max_total_name_bytes, string_limit);
        one_below!(max_report_json_bytes, "report JSON byte limit exceeded");
    }
}

#[test]
fn inventory_raised_limits_refuse_before_source_io() {
    let f = fixture("Opaque_MPLBasic.fx", "Opaque_MPLBasic.fx", 0);
    let defaults = EqgPbrLimits::default();
    let missing = f._tmp.path().join("missing.eqg");
    for (name, l) in [
        (
            "max_source_records",
            EqgPbrLimits {
                max_source_records: defaults.max_source_records + 1,
                ..defaults.clone()
            },
        ),
        (
            "max_report_records",
            EqgPbrLimits {
                max_report_records: defaults.max_report_records + 1,
                ..defaults.clone()
            },
        ),
        (
            "max_total_name_bytes",
            EqgPbrLimits {
                max_total_name_bytes: defaults.max_total_name_bytes + 1,
                ..defaults.clone()
            },
        ),
        (
            "max_report_json_bytes",
            EqgPbrLimits {
                max_report_json_bytes: defaults.max_report_json_bytes + 1,
                ..defaults
            },
        ),
    ] {
        for archive in [&f.archive, &missing] {
            let err =
                inspect_eqg_pbr_materials(archive, DescriptorSource::Loose(&f.descriptor), &l)
                    .unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("limit {name} exceeds implementation maximum")
            );
        }
    }
}
