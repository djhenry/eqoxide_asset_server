use super::*;

const SHADER: &str = "Opaque_MaxWaterFall.fx";
const PROPERTIES: &[(&str, u32)] = &[
    ("e_fSlide1Y", 0),
    ("e_TextureDiffuse0", 2),
    ("e_fSlide1X", 0),
    ("e_fSlide2Y", 0),
    ("e_fSlide2X", 0),
];
const SLIDES: [f32; 4] = [-0.35, 0.15, -0.57, 0.32];
const UV0: [[f32; 2]; 3] = [[-1.25, 0.5], [3.125, -6.5], [0.0625, 1.75]];
const UV1: [[f32; 2]; 3] = [[0.15, 0.875], [0.5, 0.25], [0.25, 0.625]];
const RGBA: [u8; 16] = [
    88, 12, 93, 0, 9, 57, 172, 72, 19, 85, 92, 193, 70, 190, 84, 255,
];

fn pixels() -> Vec<u8> {
    let image = image::RgbaImage::from_raw(2, 2, RGBA.to_vec()).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn waterfall_model(shader: &str, properties: &[(&str, u32)], terrain: bool) -> Vec<u8> {
    let mut bytes = model(shader, properties, terrain);
    let string_size = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let material = if terrain { 24 } else { 28 } + string_size;
    let mut scalars = SLIDES.into_iter();
    for (i, (_, kind)) in properties.iter().enumerate() {
        if *kind == 0 {
            let offset = material + 16 + 12 * i + 8;
            let value = scalars.next().unwrap_or(0.);
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    let vertices = bytes.len() - 2 * 20 - 3 * 44;
    for (index, (uv0, uv1)) in UV0.into_iter().zip(UV1).enumerate() {
        let offset = vertices + index * 44 + 28;
        for (i, value) in uv0.into_iter().chain(uv1).enumerate() {
            let at = offset + 4 * i;
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

fn fixture(shader: &str, properties: &[(&str, u32)], diffuse: Option<Vec<u8>>) -> Fixture {
    let mut files = vec![
        (
            "terrain.ter".into(),
            waterfall_model(shader, properties, true),
        ),
        (
            "object.mod".into(),
            waterfall_model(shader, properties, false),
        ),
    ];
    if let Some(image) = diffuse {
        files.push(("Asymmetric.PNG".into(), image));
    }
    Fixture::members(files)
}

#[test]
fn waterfall_exports_editable_scalar_blend_on_source_uv0() {
    let f = fixture(SHADER, PROPERTIES, Some(pixels()));
    let r = f.load().unwrap();
    assert_eq!(inventory(&f).unsupported_required_materials, 0);
    for row in &r.report.materials {
        assert_eq!(row.coverage, "BLEND");
        assert_eq!(row.cutoff, None);
        assert_eq!(row.base_color_factor, Some([1.; 4]));
        assert_eq!(row.double_sided, Some(false));
        assert_eq!(
            row.surface,
            Some(StaticSurfaceModel::Pbr {
                metallic: 0.,
                roughness: 0.2
            })
        );
        assert!(row
            .decisions
            .iter()
            .any(|decision| decision.contains("slide")));
        let words: Vec<_> = row
            .properties
            .iter()
            .filter(|prop| prop.kind == 0)
            .map(|prop| prop.value_word)
            .collect();
        assert_eq!(words, SLIDES.map(f32::to_bits));
    }
    for (mesh, source) in r.scene.meshes.iter().zip(&r.source.meshes) {
        assert_eq!(mesh.uvs, UV0);
        assert!(mesh
            .primitives
            .iter()
            .all(|primitive| primitive.colors.is_none()));
        for (vertex, uv1) in source.vertices.iter().zip(UV1) {
            assert_eq!(vertex.uv1, Some(uv1));
        }
    }
    assert_eq!(r.preserved_resources[0].bytes, pixels());

    let path = f._tmp.path().join("waterfall.glb");
    crate::static_scene::write_static_visual_with_surface_profile(
        &r.scene,
        &r.recommended_material_policy,
        crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
        &"0".repeat(64),
        &path,
    )
    .unwrap();
    let bytes = std::fs::read(path).unwrap();
    let glb = gltf::Gltf::from_slice(&bytes).unwrap();
    assert_eq!(glb.extensions_required().count(), 0);
    for material in glb.materials() {
        assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Blend);
        assert!(!material.double_sided());
        let pbr = material.pbr_metallic_roughness();
        assert_eq!(pbr.base_color_factor(), [1.; 4]);
        assert_eq!(pbr.roughness_factor(), 0.2);
        assert_eq!(pbr.base_color_texture().unwrap().tex_coord(), 0);
    }
    let image = glb.images().next().unwrap();
    let gltf::image::Source::View { view, .. } = image.source() else {
        panic!("image should be embedded");
    };
    let png_bytes = &glb.blob.as_deref().unwrap()[view.offset()..view.offset() + view.length()];
    assert_eq!(
        image::load_from_memory(png_bytes)
            .unwrap()
            .to_rgba8()
            .as_raw(),
        &RGBA
    );
    #[cfg(feature = "editable-visual")]
    crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
}

#[test]
fn waterfall_requires_exact_properties_and_valid_diffuse() {
    let mut mistyped = PROPERTIES.to_vec();
    mistyped[0].1 = 2;
    let mut duplicate = PROPERTIES.to_vec();
    duplicate[0] = duplicate[2];
    for (properties, marker) in [
        (&PROPERTIES[1..], "cardinality mismatch"),
        (&mistyped, "wrong-kind material property"),
        (&duplicate, "duplicate material property"),
    ] {
        let error = fixture(SHADER, properties, Some(pixels()))
            .load()
            .unwrap_err();
        assert!(format!("{error:#}").contains(marker), "{error:#}");
    }
    let bad = fixture(SHADER, PROPERTIES, Some(b"invalid PNG".to_vec()));
    assert_eq!(inventory(&bad).unsupported_required_materials, 0);
    let error = bad.load().unwrap_err();
    assert!(
        format!("{error:#}").contains("validate required image"),
        "{error:#}"
    );
}
