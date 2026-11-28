use super::*;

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

fn with_cube(shader: &str, props: &[(&str, u32)], mixed: Option<bool>) -> Fixture {
    let mesh = |ter| {
        model_with_images(shader, props, ter, |name| {
            if name == ENV || (mixed == Some(ter) && name == "e_TextureNormal0") {
                if ter {
                    "Sky.DDS"
                } else {
                    "sky.dds"
                }
            } else {
                "Asymmetric.PNG"
            }
        })
    };
    Fixture::members(vec![
        ("terrain.ter".into(), mesh(true)),
        ("object.mod".into(), mesh(false)),
        ("Sky.DDS".into(), tiny_cube()),
        ("Asymmetric.PNG".into(), png()),
    ])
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
