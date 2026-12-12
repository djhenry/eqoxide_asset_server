use super::*;

const ADDITIVE: &str = "AddAlpha_MaxC1.fx";
const DIFFUSE: &str = "e_TextureDiffuse0";

fn png_with_alpha() -> Vec<u8> {
    let pixels = vec![128, 80, 32, 15, 128, 80, 32, 16, 0, 0, 0, 255, 1, 0, 0, 255];
    let image = image::RgbaImage::from_raw(4, 1, pixels).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn fixture(props: &[(&str, u32)]) -> Fixture {
    Fixture::members(vec![
        ("terrain.ter".into(), model(ADDITIVE, props, true)),
        (
            "object.mod".into(),
            model("Opaque_MaxC1.fx", &[(DIFFUSE, 2)], false),
        ),
        ("Asymmetric.PNG".into(), png_with_alpha()),
    ])
}

#[test]
fn addalpha_uses_inclusive_alpha_test_and_separate_derived_texture() {
    let f = fixture(&[(DIFFUSE, 2)]);
    for version in [1, 2] {
        if version == 1 {
            std::fs::write(&f.descriptor, sole_object_descriptor(1)).unwrap();
        } else {
            std::fs::write(&f.descriptor, descriptor()).unwrap();
        }
        assert_eq!(inventory(&f).unsupported_required_materials, 0);
        let resolved = f.load().unwrap();
        assert_eq!(resolved.scene.materials.len(), 2);
        assert_eq!(resolved.scene.textures.len(), 2);
        assert_eq!(resolved.preserved_resources.len(), 1);
        assert_eq!(resolved.preserved_resources[0].bytes, png_with_alpha());
        let additive = &resolved.scene.materials[0];
        let opaque = &resolved.scene.materials[1];
        assert_eq!(additive.alpha_mode, StaticAlphaMode::Blend);
        assert_eq!(opaque.alpha_mode, StaticAlphaMode::Opaque);
        assert_eq!(
            resolved.recommended_material_policy.overrides.get(&0),
            Some(&StaticSurfaceModel::Unlit)
        );
        let derived = additive.texture_index.unwrap();
        let original = opaque.texture_index.unwrap();
        assert_ne!(derived, original);
        let original = image::load_from_memory(&resolved.scene.textures[original].png_bytes)
            .unwrap()
            .into_rgba8();
        assert_eq!(original.get_pixel(0, 0).0, [128, 80, 32, 15]);
        let texture = &resolved.scene.textures[derived];
        assert_eq!(texture.png_bytes[24], 16);
        let transformed = image::load_from_memory(&texture.png_bytes)
            .unwrap()
            .into_rgba16();
        let samples = transformed
            .pixels()
            .map(|pixel| pixel.0)
            .collect::<Vec<_>>();
        assert_eq!(samples[0], [0, 0, 0, 0]);
        assert_eq!(samples[2], [0, 0, 0, 0]);
        let to_linear = |sample: f64| {
            if sample <= 0.04045 {
                sample / 12.92
            } else {
                ((sample + 0.055) / 1.055).powf(2.4)
            }
        };
        for (actual, original) in samples[1][..3].iter().zip([128, 80, 32]) {
            let result = to_linear(f64::from(*actual) / 65535.) * f64::from(samples[1][3]) / 65535.;
            assert!((result - to_linear(f64::from(original) / 255.)).abs() < 2e-5);
        }
        assert!(samples[3][3] > 0, "dim color must keep nonzero coverage");
        let report = serde_json::to_value(&resolved.report.resources[0]).unwrap();
        assert_eq!(report["additive_preview"]["output_texture_index"], derived);
        assert_eq!(resolved.report.budget.decoded_pixel_bytes, 64);
    }
}

#[test]
fn addalpha_refuses_wrong_typed_schema_and_enforces_derived_image_budget() {
    let wrong = fixture(&[(DIFFUSE, 0)]);
    assert!(format!("{:#}", wrong.load().unwrap_err()).contains("wrong-kind"));
    let f = fixture(&[(DIFFUSE, 2)]);
    let resolved = f.load().unwrap();
    let mut limits = EqgPbrLimits::default();
    limits.max_normalized_png_bytes = resolved.report.budget.normalized_png_bytes - 1;
    let error = load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), &limits)
        .unwrap_err();
    assert!(format!("{error:#}").contains("normalized PNG byte"));
}
