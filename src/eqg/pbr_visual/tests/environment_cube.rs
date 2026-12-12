use super::*;
use crate::source_material::decode_static_texture;

const ENV: &str = "e_TextureEnvironment0";
const WATER: &str = "Opaque_MaxWater.fx";
const NINE: &[(&str, u32)] = &[
    ("e_TextureDiffuse0", 2),
    ("e_TextureNormal0", 2),
    (ENV, 2),
    ("e_fFresnelBias", 0),
    ("e_fFresnelPower", 0),
    ("e_fReflectionAmount", 0),
    ("e_fReflectionColor", 3),
    ("e_fWaterColor1", 3),
    ("e_fWaterColor2", 3),
];

fn tiny_cube() -> Vec<u8> {
    let mut b = vec![0; 128 + 6 * 8];
    b[..4].copy_from_slice(b"DDS ");
    for (off, val) in [
        (4, 124u32),
        (8, 6),
        (12, 1),
        (16, 1),
        (76, 32),
        (80, 4),
        (112, 0xfe00),
    ] {
        b[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }
    b[84..88].copy_from_slice(b"DXT1");
    b
}

fn with_dds(shader: &str, props: &[(&str, u32)], mixed: Option<bool>, dds: Vec<u8>) -> Fixture {
    let mesh = |ter| {
        let mut bytes = model_with_images(shader, props, ter, |name| {
            if name == ENV || (mixed == Some(ter) && name == "e_TextureNormal0") {
                if ter {
                    "Sky.DDS"
                } else {
                    "sky.dds"
                }
            } else {
                "Asymmetric.PNG"
            }
        });
        let string_bytes = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        let first_property = if ter { 24 } else { 28 } + string_bytes as usize + 16;
        for (index, &(name, kind)) in props.iter().enumerate() {
            if let Some((_, word)) = SLIDE_WORDS
                .iter()
                .find(|(slide, _)| kind == 0 && *slide == name)
            {
                let offset = first_property + index * 12 + 8;
                bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
            }
        }
        bytes
    };
    Fixture::members(vec![
        ("terrain.ter".into(), mesh(true)),
        ("object.mod".into(), mesh(false)),
        ("Sky.DDS".into(), dds),
        ("Asymmetric.PNG".into(), png()),
    ])
}

fn with_cube(shader: &str, props: &[(&str, u32)], mixed: Option<bool>) -> Fixture {
    with_dds(shader, props, mixed, tiny_cube())
}

fn tiny_2d_bc1() -> Vec<u8> {
    let mut dds = tiny_cube();
    dds.truncate(128 + 8);
    for (offset, value) in [
        (8, 0x81007u32),
        (12, 4),
        (16, 4),
        (20, 8),
        (108, 0x1000),
        (112, 0),
    ] {
        dds[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    dds
}

fn assert_preview_limits_refuse_before_archive_open(dds: Vec<u8>) {
    let f = with_dds(WATER, NINE, None, dds);
    f.load().unwrap();
    let defaults = EqgPbrLimits::default();
    let missing = f._tmp.path().join("missing.eqg");
    for (field, limits) in [
        (
            "max_member_bytes",
            EqgPbrLimits {
                max_member_bytes: defaults.max_member_bytes + 1,
                ..defaults.clone()
            },
        ),
        (
            "max_decoded_pixel_bytes",
            EqgPbrLimits {
                max_decoded_pixel_bytes: defaults.max_decoded_pixel_bytes + 1,
                ..defaults
            },
        ),
    ] {
        for archive in [&f.archive, &missing] {
            let err =
                load_eqg_pbr_preview(archive, DescriptorSource::Loose(&f.descriptor), &limits)
                    .err()
                    .expect("raised preview limits must refuse");
            assert_eq!(
                err.to_string(),
                format!("limit {field} exceeds implementation maximum")
            );
        }
    }
}

#[test]
fn raised_preview_limits_refuse_2d_before_archive_open() {
    assert_preview_limits_refuse_before_archive_open(tiny_2d_bc1());
}

#[test]
fn raised_preview_limits_refuse_cube_before_archive_open() {
    assert_preview_limits_refuse_before_archive_open(tiny_cube());
}

#[test]
fn cube_marked_2d_dds_has_no_single_image_fallback() {
    let dds = tiny_2d_bc1();
    with_dds(WATER, NINE, Some(false), dds.clone())
        .load()
        .unwrap();
    for marker in [0x200u32, 0x400] {
        let mut marked = dds.clone();
        marked[112..116].copy_from_slice(&marker.to_le_bytes());
        let err = decode_static_texture("marked", &marked, TextureDecodePolicy::PreserveRgba)
            .err()
            .unwrap();
        assert!(
            format!("{err:#}").contains("DDS cube or volume requires a separate representation")
        );

        let mixed = with_dds(WATER, NINE, Some(false), marked.clone())
            .load()
            .err()
            .unwrap();
        let message = format!("{mixed:#}");
        assert!(message.contains("DDS cube requires environment-only uses"));
        assert!(message.contains("cube marker excludes single-image DDS decoding"));

        let environment = with_dds(WATER, NINE, None, marked).load().err().unwrap();
        assert!(format!("{environment:#}").contains("six complete faces"));
    }
}

#[test]
fn water_cube_public_resolver_accepts_nine_and_validates_environment_once() {
    let f = with_cube(WATER, NINE, None);
    let r = f.load().unwrap();
    assert_eq!(r.scene.textures.len(), 1);
    assert_eq!(r.report.budget.decoded_pixel_bytes, 32 + 768);
    assert_eq!(r.preserved_resources[1].bytes, tiny_cube());
    let row = &r.report.resources[1];
    assert_eq!(row.uses.len(), 2);
    assert_eq!(row.output_texture_index, None);
    assert_eq!(row.normalized_png_bytes, 0);
}

#[test]
fn existing_schema_public_resolver_accepts_environment_cube() {
    let (shader, props) = FAMILIES[5];
    let f = with_cube(shader, props, None);
    assert_eq!(f.load().unwrap().preserved_resources[1].bytes, tiny_cube());
}

#[test]
fn shared_cube_requires_exclusively_environment_uses_in_either_order() {
    for mixed in [true, false] {
        let f = with_cube(WATER, NINE, Some(mixed));
        let err = f.load().err().unwrap();
        assert!(format!("{err:#}").contains("environment-only"));
    }
    let mut reversed = NINE.to_vec();
    reversed.reverse();
    let error = with_cube(WATER, &reversed, Some(false))
        .load()
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("environment-only"));
}

#[test]
fn water_schemas_require_exact_typed_membership_in_resolver_and_inventory() {
    for valid in [NINE, FAMILIES[11].1] {
        let mut reversed = valid.to_vec();
        reversed.reverse();
        let mut extra = reversed.clone();
        extra.push(("unused", 0));
        let mut duplicate = reversed.clone();
        duplicate[1] = duplicate[0];
        let mut wrong = reversed.clone();
        wrong[0].1 = 1;
        let mut hybrid = reversed.clone();
        hybrid[0] = if valid.len() == 9 {
            ("e_fSlide1X", 0)
        } else {
            (ENV, 2)
        };
        for (props, ok) in [
            (&reversed[..], true),
            (&reversed[1..], false),
            (&extra, false),
            (&duplicate, false),
            (&wrong, false),
            (&hybrid, false),
        ] {
            let f = Fixture::new(WATER, props);
            let inventory = inventory(&f);
            assert_eq!(inventory.readiness, "not-evaluated");
            assert_eq!(
                inventory.unsupported_required_materials,
                if ok { 0 } else { 2 }
            );
            assert_eq!(f.load().is_ok(), ok);
        }
    }
}

#[test]
fn cube_report_and_remaining_work_limits_are_charged_once() {
    let f = with_cube(WATER, NINE, None);
    let preview = f.load().unwrap();
    let r = &preview.report;
    let control = Fixture::members(vec![
        (
            "terrain.ter".into(),
            model_with_images(WATER, NINE, true, |n| {
                if n == ENV {
                    "Sky.DDS"
                } else {
                    "Asymmetric.PNG"
                }
            }),
        ),
        (
            "object.mod".into(),
            model_with_images(WATER, NINE, false, |n| {
                if n == ENV {
                    "sky.dds"
                } else {
                    "Asymmetric.PNG"
                }
            }),
        ),
        ("Sky.DDS".into(), png()),
        ("Asymmetric.PNG".into(), png()),
    ])
    .load()
    .unwrap();
    let rows = serde_json::to_value(&r.resources).unwrap();
    assert!(rows[0].get("environment_cube").is_none());
    assert_eq!(rows[1]["environment_cube"]["state"], "preserved-unapplied");
    assert_eq!(rows[1]["environment_cube"]["face_count"], 6);
    assert_eq!(rows[1]["environment_cube"]["validated_subresources"], 6);
    assert_eq!(rows[1]["environment_cube"]["validation_work_bytes"], 768);
    assert_eq!(rows[1]["width"], 1);
    assert_eq!(rows[1]["height"], 1);
    assert_eq!(
        r.budget.report_records,
        control.report.budget.report_records + 1
    );
    assert_eq!(
        r.budget.report_string_bytes,
        control.report.budget.report_string_bytes + 64 + "preserved-unapplied".len()
    );
    assert_eq!(
        r.budget.normalized_png_bytes,
        r.resources[0].normalized_png_bytes
    );
    let limits = EqgPbrLimits {
        max_report_records: r.budget.report_records,
        max_total_name_bytes: r.budget.report_string_bytes,
        max_decoded_pixel_bytes: 800,
        max_normalized_png_bytes: r.budget.normalized_png_bytes,
        max_preserved_resource_bytes: r.budget.preserved_resource_bytes,
        max_report_json_bytes: bounded_json(r, usize::MAX).unwrap().len(),
        ..Default::default()
    };
    let load = |l: &EqgPbrLimits| {
        load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), l)
    };
    load(&limits).unwrap();
    macro_rules! below {
        ($field:ident) => {{
            let mut small = limits.clone();
            small.$field -= 1;
            assert!(load(&small).is_err(), stringify!($field));
        }};
    }
    below!(max_report_records);
    below!(max_total_name_bytes);
    below!(max_report_json_bytes);
    below!(max_decoded_pixel_bytes);
    below!(max_normalized_png_bytes);
    below!(max_preserved_resource_bytes);
}

// Synthetic only: independently pack BGRA, hash intended RGBA in face-major order.
fn rgb32_cube() -> (Vec<u8>, String) {
    let mut b = vec![0; 128];
    b[..4].copy_from_slice(b"DDS ");
    for (offset, value) in [
        (4, 124u32),
        (8, 0x81007),
        (12, 2),
        (16, 2),
        (20, 16),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 0xff0000),
        (96, 0xff00),
        (100, 0xff),
        (104, 0xff000000),
        (108, 0x1000),
        (112, 0xfe00),
    ] {
        b[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    let mut oracle = blake3::Hasher::new();
    oracle.update(b"eqoxide-dds-rgb32-cube-validation-rgba8-v1\0");
    for face in 0..6u8 {
        oracle.update(&[face]);
        for value in [0u32, 2, 2] {
            oracle.update(&value.to_le_bytes());
        }
        for texel in 0..4u8 {
            let rgba = [
                11 + face * 7 + texel,
                80 + texel * 3,
                150 + face,
                [0, 1, 127, 255][texel as usize],
            ];
            b.extend_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
            oracle.update(&rgba);
        }
    }
    (b, oracle.finalize().to_hex().to_string())
}

#[test]
fn rgb32_cube_resolver_preserves_aliases_and_exact_rgba_digest() {
    let (bytes, expected) = rgb32_cube();
    let (shader, props) = FAMILIES[5];
    let f = with_dds(shader, props, None, bytes.clone());
    let preview = f.load().unwrap();
    let row = &preview.report.resources[1];
    assert_eq!(preview.preserved_resources[1].bytes, bytes);
    assert_eq!(row.uses.len(), 2);
    assert_eq!(row.output_texture_index, None);
    assert_eq!(row.normalized_png_bytes, 0);
    let value = serde_json::to_value(row).unwrap();
    assert_eq!(value["environment_cube"]["state"], "preserved-unapplied");
    assert_eq!(value["environment_cube"]["face_count"], 6);
    assert_eq!(value["environment_cube"]["mip_levels"], 1);
    assert_eq!(value["environment_cube"]["validated_subresources"], 6);
    assert_eq!(value["environment_cube"]["validation_work_bytes"], 192);
    assert_eq!(
        value["environment_cube"]["validation_rgba8_blake3"],
        expected
    );
    assert_eq!(preview.report.budget.decoded_pixel_bytes, 32 + 192);
    for maximum in [224, 223] {
        let limits = EqgPbrLimits {
            max_decoded_pixel_bytes: maximum,
            ..Default::default()
        };
        assert_eq!(
            load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), &limits)
                .is_ok(),
            maximum == 224
        );
    }
    assert!(crate::source_material::validate_static_bc1_cube(
        &bytes,
        &crate::source_material::CubeValidationLimits::default()
    )
    .is_err());
    assert!(decode_static_texture("cube", &bytes, TextureDecodePolicy::PreserveRgba).is_err());
    let mut explicit_one = bytes;
    explicit_one[28..32].copy_from_slice(&1u32.to_le_bytes());
    assert!(with_dds(shader, props, None, explicit_one).load().is_ok());
}

#[test]
fn rgb32_cube_rejects_unobserved_layouts_and_incomplete_payload() {
    let (bytes, _) = rgb32_cube();
    let (shader, props) = FAMILIES[5];
    for (offset, value) in [
        (4, 123u32),
        (8, 0x8100f),
        (8, 0x1007),
        (12, 0),
        (12, 3),
        (16, 8193),
        (20, 8),
        (20, 32),
        (24, 1),
        (28, 2),
        (76, 31),
        (80, 0x40),
        (80, 0x45),
        (84, u32::from_le_bytes(*b"DX10")),
        (88, 24),
        (92, 0xff),
        (96, 0xff),
        (100, 0xff00),
        (104, 0),
        (108, 0x1008),
        (112, 0xfc00),
        (112, 0xfe01),
        (112, 0x20fe00),
        (116, 1),
        (120, 1),
    ] {
        let mut bad = bytes.clone();
        bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(
            with_dds(shader, props, None, bad).load().is_err(),
            "offset {offset}, value {value:x}"
        );
    }
    for length in [0, 4, 127, 128, 143, bytes.len() - 1] {
        assert!(with_dds(shader, props, None, bytes[..length].to_vec())
            .load()
            .is_err());
    }
    let mut suffix = bytes.clone();
    suffix.push(0);
    assert!(with_dds(shader, props, None, suffix).load().is_err());
    for mixed in [true, false] {
        let error = with_dds(shader, props, Some(mixed), bytes.clone())
            .load()
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("environment-only"));
    }
    let diffuse = model_with_images("Opaque_MaxC1.fx", &[("e_TextureDiffuse0", 2)], true, |_| {
        "Sky.DDS"
    });
    let object = model_with_images(
        "Opaque_MaxC1.fx",
        &[("e_TextureDiffuse0", 2)],
        false,
        |_| "Sky.DDS",
    );
    let error = Fixture::members(vec![
        ("terrain.ter".into(), diffuse),
        ("object.mod".into(), object),
        ("Sky.DDS".into(), bytes),
    ])
    .load()
    .err()
    .unwrap();
    assert!(format!("{error:#}").contains("environment-only"));
}

#[test]
fn rgb32_cube_preflights_each_limit_and_preserves_bc1_dispatch() {
    use crate::source_material::{validate_environment_cube, CubeValidationLimits};
    let (bytes, _) = rgb32_cube();
    let exact = CubeValidationLimits {
        max_encoded_bytes: 224,
        max_face_dimension: 2,
        max_validation_work_bytes: 192,
    };
    assert!(validate_environment_cube(&bytes, &exact).is_ok());
    for limits in [
        CubeValidationLimits {
            max_encoded_bytes: 223,
            ..exact
        },
        CubeValidationLimits {
            max_face_dimension: 1,
            ..exact
        },
        CubeValidationLimits {
            max_validation_work_bytes: 191,
            ..exact
        },
    ] {
        assert!(validate_environment_cube(&bytes, &limits).is_err());
    }
    let limits = CubeValidationLimits::default();
    for raised in [
        CubeValidationLimits {
            max_encoded_bytes: limits.max_encoded_bytes + 1,
            ..limits
        },
        CubeValidationLimits {
            max_face_dimension: limits.max_face_dimension + 1,
            ..limits
        },
        CubeValidationLimits {
            max_validation_work_bytes: limits.max_validation_work_bytes + 1,
            ..limits
        },
    ] {
        assert!(validate_environment_cube(&bytes, &raised).is_err());
    }
    let bc1 = tiny_cube();
    assert_eq!(
        validate_environment_cube(&bc1, &limits)
            .unwrap()
            .validation_rgba8_blake3(),
        crate::source_material::validate_static_bc1_cube(&bc1, &limits)
            .unwrap()
            .validation_rgba8_blake3()
    );
}

const SLIDE_WORDS: [(&str, u32); 4] = [
    ("e_fSlide1X", 0xbf800001),
    ("e_fSlide1Y", 0x3eaaaaab),
    ("e_fSlide2X", 0),
    ("e_fSlide2Y", 0x456789ab),
];

fn combined_water_properties() -> Vec<(&'static str, u32)> {
    NINE.iter()
        .copied()
        .chain(SLIDE_WORDS.map(|(name, _)| (name, 0)))
        .collect()
}

fn bake_water(fixture: &Fixture, r: &ResolvedEqgPbrPreview) -> Vec<u8> {
    let path = fixture._tmp.path().join("water.glb");
    crate::static_scene::write_static_visual_with_surface_profile(
        &r.scene,
        &r.recommended_material_policy,
        crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
        &"0".repeat(64),
        &path,
    )
    .unwrap();
    std::fs::read(path).unwrap()
}

#[test]
fn combined_water_keeps_slide_words_and_rgb32_cube_without_changing_the_glb_policy() {
    let (bytes, expected_digest) = rgb32_cube();
    let mut props = combined_water_properties();
    props.reverse(); // The source order is independent of the exact typed set.
    let f = with_dds(WATER, &props, None, bytes.clone());
    let r = f
        .load()
        .expect("combined water with a supported RGB32 cube");
    let inv = inventory(&f);
    assert_eq!(inv.unsupported_required_materials, 0);
    assert_eq!(inv.readiness, "not-evaluated");

    assert_eq!(r.scene.textures.len(), 1);
    assert_eq!(r.scene.meshes[0].uvs, [[0., 0.], [1., 0.], [0., 1.]]);
    let pixels = image::load_from_memory(&r.scene.textures[0].png_bytes)
        .unwrap()
        .to_rgba8();
    assert_eq!(
        pixels.as_raw(),
        &[255, 0, 0, 191, 0, 255, 0, 192, 0, 0, 255, 193, 17, 33, 65, 255]
    );
    assert_eq!(r.preserved_resources.len(), 2);
    let cube = r
        .report
        .resources
        .iter()
        .position(|row| row.exact_name == "Sky.DDS")
        .unwrap();
    assert_eq!(r.preserved_resources[cube].bytes, bytes);
    let cube_row = &r.report.resources[cube];
    assert_eq!(cube_row.output_texture_index, None);
    assert_eq!(cube_row.normalized_png_bytes, 0);
    assert_eq!(cube_row.uses.len(), 2);
    for (usage, name) in cube_row.uses.iter().zip(["Sky.DDS", "sky.dds"]) {
        assert_eq!(usage.requested_name, name);
        assert_eq!(usage.role, TextureRole::Environment);
    }
    let validation = cube_row.environment_cube.as_ref().unwrap();
    assert_eq!(validation.state, "preserved-unapplied");
    assert_eq!(validation.validated_subresources, 6);
    assert_eq!(validation.validation_rgba8_blake3, expected_digest);
    assert_eq!(r.report.budget.decoded_pixel_bytes, 32 + 192);
    for row in &r.report.materials {
        assert_eq!(
            row.properties
                .iter()
                .map(|p| (p.name.as_str(), p.kind))
                .collect::<Vec<_>>(),
            props
        );
        let source = &r.source.meshes[row.source_mesh_index].materials[row.source_material_ordinal];
        for (reported, raw) in row.properties.iter().zip(&source.properties) {
            assert_eq!(
                (reported.raw_name_offset, reported.value_word),
                (raw.name_offset, raw.value)
            );
            if reported.name == ENV {
                assert_eq!(reported.resource_index, Some(cube));
            }
        }
        for (name, word) in SLIDE_WORDS {
            let slide = row.properties.iter().find(|p| p.name == name).unwrap();
            assert_eq!(slide.value_word, word);
            assert!(slide.resource_index.is_none());
        }
    }

    let glb = bake_water(&f, &r);
    for control in [NINE, FAMILIES[11].1] {
        let f = with_dds(WATER, control, None, bytes.clone());
        assert_eq!(glb, bake_water(&f, &f.load().unwrap()));
    }
    let asset = gltf::Gltf::from_slice(&glb).unwrap();
    assert_eq!(asset.images().len(), 1);
    for m in asset.materials() {
        assert_eq!(m.alpha_mode(), gltf::material::AlphaMode::Blend);
        assert!(m.double_sided());
        let pbr = m.pbr_metallic_roughness();
        assert_eq!(pbr.base_color_factor(), [1., 1., 1., 0.55]);
        assert_eq!(pbr.base_color_texture().unwrap().tex_coord(), 0);
        assert_eq!(pbr.metallic_factor(), 0.);
        assert_eq!(pbr.roughness_factor(), 0.2);
    }
    #[cfg(feature = "editable-visual")]
    crate::editable_visual::export_editable_visual(&glb, &Default::default()).unwrap();
}

#[test]
fn combined_water_keeps_exact_schema_and_environment_refusals() {
    let (bytes, _) = rgb32_cube();
    let props = combined_water_properties();
    let mut duplicate = props.clone();
    duplicate[12] = duplicate[11];
    let mut wrong_kind = props.clone();
    wrong_kind[12].1 = 1;
    let mut extra = props.clone();
    extra.push(("unrecognized", 0));
    for (shader, invalid, reason) in [
        (
            "Opaque_MaxWater.FX",
            props.as_slice(),
            "unsupported required shader",
        ),
        (WATER, &duplicate, "duplicate material property"),
        (WATER, &wrong_kind, "unknown or wrong-kind"),
        (WATER, &props[..12], "unknown or wrong-kind"),
        (WATER, &extra, "cardinality mismatch"),
    ] {
        let f = with_dds(shader, invalid, None, bytes.clone());
        assert_eq!(inventory(&f).unsupported_required_materials, 2);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(reason), "{error}");
    }
    assert_eq!(
        inventory(&with_dds(WATER, FAMILIES[11].1, None, bytes.clone()))
            .unsupported_required_materials,
        0
    );

    let invalid_cube = with_dds(WATER, &props, None, bytes[..bytes.len() - 1].to_vec());
    let mixed_use = with_dds(WATER, &props, Some(false), bytes);
    for (f, reason) in [(invalid_cube, "payload"), (mixed_use, "environment-only")] {
        assert_eq!(inventory(&f).unsupported_required_materials, 0);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(reason), "{error}");
    }
}
