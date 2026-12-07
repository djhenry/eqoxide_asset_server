use super::*;

const SHADER: &str = "Opaque_MaxCG1.fx";
const DIFFUSE: &str = "e_TextureDiffuse0";
const GLOW: &str = "e_TextureGlow0";
const PROPERTIES: &[(&str, u32)] = &[(DIFFUSE, 2), (GLOW, 2)];

fn glow_png(samples: [u16; 8]) -> Vec<u8> {
    let image =
        image::ImageBuffer::<image::Rgba<u16>, _>::from_raw(2, 1, samples.to_vec()).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn fixture(profile: &[(&str, u32)], glow: Option<Vec<u8>>) -> Fixture {
    let model = |terrain| {
        model_with_images(SHADER, profile, terrain, |p| {
            if p == GLOW {
                "Glow.PNG"
            } else {
                "Asymmetric.PNG"
            }
        })
    };
    let mut members = vec![
        ("terrain.ter".into(), model(true)),
        ("object.mod".into(), model(false)),
        ("Asymmetric.PNG".into(), png()),
    ];
    if let Some(bytes) = glow {
        members.push(("glow.png".into(), bytes));
    }
    Fixture::members(members)
}

#[test]
fn maxcg1_reuses_diffuse_for_emission_and_preserves_glow_input() {
    let glow = glow_png([65535, 32768, 0, 0, 65535, 32768, 0, 65535]);
    for version in [1, 2] {
        let fixture = fixture(PROPERTIES, Some(glow.clone()));
        if version == 1 {
            std::fs::write(&fixture.descriptor, sole_object_descriptor(1)).unwrap();
        }
        let inventory = inventory(&fixture);
        assert_eq!(inventory.required_materials, 2);
        assert_eq!(inventory.unsupported_required_materials, 0);
        let loaded = fixture.load().unwrap();
        assert_eq!(loaded.source.version, version);
        assert_eq!(loaded.scene.textures.len(), 1);
        assert_eq!(loaded.preserved_resources.len(), 2);
        assert!(loaded
            .preserved_resources
            .iter()
            .any(|resource| resource.bytes == glow));
        assert_eq!(loaded.report.budget.decoded_pixel_bytes, 64);
        let rows = serde_json::to_value(&loaded.report.materials).unwrap();
        let expected = ((32768.0 / 65535.0 + 0.055) / 1.055_f64).powf(2.4);
        for row in rows.as_array().unwrap() {
            assert_eq!(row["coverage"], "OPAQUE");
            assert_eq!(
                row["emission"]["texture_index"],
                row["output_texture_index"]
            );
            assert_eq!(row["emission"]["factor"][0], 1.0);
            assert!((row["emission"]["factor"][1].as_f64().unwrap() - expected).abs() < 1e-7);
            assert_eq!(row["emission"]["factor"][2], 0.0);
        }
    }
}

#[test]
fn maxcg1_refuses_nonuniform_glow_and_incomplete_inputs() {
    let varied = glow_png([65535, 32768, 0, 0, 65535, 32769, 0, 0]);
    let fixture_with_gradient = fixture(PROPERTIES, Some(varied));
    let error = format!("{:#}", fixture_with_gradient.load().unwrap_err());
    assert!(error.contains("constant decoded glow RGB"), "{error}");
    assert!(fixture(PROPERTIES, None).load().is_err());
    assert!(fixture(&[(DIFFUSE, 2), (GLOW, 0)], Some(png()))
        .load()
        .is_err());
    assert!(fixture(PROPERTIES, Some(b"invalid image".to_vec()))
        .load()
        .is_err());
}
