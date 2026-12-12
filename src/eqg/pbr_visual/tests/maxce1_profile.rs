use super::*;

const SHADER: &str = "Alpha_MaxCE1.fx";
const DIFFUSE: &str = "e_TextureDiffuse0";
const ENVIRONMENT: &str = "e_TextureEnvironment";
const GLOSS: &str = "e_fGloss0";
const PROPERTIES: &[(&str, u32)] = &[
    ("e_fShininess0", 0),
    (DIFFUSE, 2),
    (GLOSS, 0),
    (ENVIRONMENT, 2),
    ("e_fEnvMapStrength0", 0),
];

fn object(props: &[(&str, u32)], version: u32, gloss: f32) -> Vec<u8> {
    let mut bytes = model_with_images(SHADER, props, false, |name| {
        if name == DIFFUSE {
            "Asymmetric.PNG"
        } else {
            "env.png"
        }
    });
    let string_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let properties = 28 + string_len + 16;
    for (index, (name, kind)) in props.iter().enumerate() {
        if *kind == 0 {
            let value = match *name {
                GLOSS => gloss,
                "e_fShininess0" => 3.,
                _ => 2.,
            };
            let start = properties + 12 * index + 8;
            bytes[start..start + 4].copy_from_slice(&value.to_bits().to_le_bytes());
        }
    }
    if version == 2 {
        let vertices = properties + 12 * props.len();
        for index in (0..3).rev() {
            let start = vertices + 44 * index;
            bytes.drain(start + 36..start + 44);
            bytes.drain(start + 24..start + 28);
        }
        word(&mut bytes, 0); // No secondary UV table in this fixture.
        bytes[4..8].copy_from_slice(&version.to_le_bytes());
    }
    bytes
}

fn diffuse(alpha: u16, rgba16: bool) -> Vec<u8> {
    let mut png = Cursor::new(Vec::new());
    if rgba16 {
        image::ImageBuffer::from_pixel(1, 1, image::Rgba([32768, 4096, 13107, alpha]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
    } else {
        image::RgbaImage::from_pixel(1, 1, image::Rgba([128, 16, 51, alpha as u8]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
    }
    png.into_inner()
}

fn fixture(
    props: &[(&str, u32)],
    version: u32,
    gloss: f32,
    texture: Vec<u8>,
    environment: Option<Vec<u8>>,
) -> Fixture {
    let mut members = vec![
        (
            "terrain.ter".into(),
            model("Opaque_MaxC1.fx", &[(DIFFUSE, 2)], true),
        ),
        ("object.mod".into(), object(props, version, gloss)),
        ("Asymmetric.PNG".into(), texture),
    ];
    if let Some(environment) = environment {
        members.push(("env.png".into(), environment));
    }
    let f = Fixture::members(members);
    std::fs::write(&f.descriptor, sole_object_descriptor(1)).unwrap();
    f
}

#[test]
fn maxce1_bakes_lit_blend_with_editable_gloss_and_ordinary_diffuse_alias() {
    let source_diffuse = diffuse(68, false);
    let environment = png();
    let f = fixture(
        PROPERTIES,
        2,
        0.625,
        source_diffuse.clone(),
        Some(environment.clone()),
    );
    assert_eq!(inventory(&f).unsupported_required_materials, 0);
    let resolved = f.load().unwrap();
    assert_eq!(resolved.scene.materials.len(), 2);
    assert_eq!(resolved.scene.textures.len(), 1);
    assert!(resolved
        .preserved_resources
        .iter()
        .any(|r| r.bytes == source_diffuse));
    let env = resolved
        .report
        .resources
        .iter()
        .find(|r| r.exact_name == "env.png")
        .unwrap();
    assert!(env.output_texture_index.is_none());
    assert_eq!(env.uses[0].role, TextureRole::Environment);
    assert!(resolved
        .preserved_resources
        .iter()
        .any(|r| r.bytes == environment));
    assert_eq!(resolved.report.budget.decoded_pixel_bytes, 8 + 4 + 32);
    for material in &resolved.scene.materials {
        assert_eq!(material.texture_index, Some(0));
    }
    let normalized = image::load_from_memory(&resolved.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgba8();
    assert_eq!(normalized.get_pixel(0, 0).0, [128, 16, 51, 68]);

    let output = f._tmp.path().join("visual.glb");
    crate::static_scene::write_static_visual_with_surface_profile(
        &resolved.scene,
        &resolved.recommended_material_policy,
        crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
        &"0".repeat(64),
        &output,
    )
    .unwrap();
    let bytes = std::fs::read(output).unwrap();
    let gltf = gltf::Gltf::from_slice(&bytes).unwrap();
    let mut materials = gltf.materials();
    assert_eq!(
        materials.next().unwrap().alpha_mode(),
        gltf::material::AlphaMode::Opaque
    );
    let gloss = materials.next().unwrap();
    assert_eq!(gloss.alpha_mode(), gltf::material::AlphaMode::Blend);
    assert!(gloss.alpha_cutoff().is_none());
    assert!(!gloss.double_sided());
    assert_eq!(gloss.pbr_metallic_roughness().roughness_factor(), 0.375);
    assert_eq!(gloss.pbr_metallic_roughness().metallic_factor(), 0.);
    assert_eq!(gloss.pbr_metallic_roughness().base_color_factor(), [1.; 4]);
    assert_eq!(gltf.images().len(), 1);
    assert!(gltf.meshes().all(|m| m
        .primitives()
        .all(|p| p.get(&gltf::Semantic::Colors(0)).is_none())));
    #[cfg(feature = "editable-visual")]
    {
        eqoxide_assets::decode_static_visual(&bytes, &Default::default()).unwrap();
        crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
    }
}

#[test]
fn maxce1_checks_alpha_at_source_precision_and_charges_the_scan() {
    for (accepted, refused, rgba16) in [(16, 15, false), (4112, 4111, true)] {
        let f = fixture(PROPERTIES, 2, 0.5, diffuse(accepted, rgba16), Some(png()));
        let r = f.load().unwrap();
        let mut limits = EqgPbrLimits::default();
        limits.max_decoded_pixel_bytes = r.report.budget.decoded_pixel_bytes - 1;
        let budget_error =
            load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), &limits)
                .unwrap_err();
        assert!(format!("{budget_error:#}").contains("decoded pixel work"));
        let f = fixture(PROPERTIES, 2, 0.5, diffuse(refused, rgba16), Some(png()));
        assert_eq!(inventory(&f).unsupported_required_materials, 0);
        assert!(format!("{:#}", f.load().unwrap_err()).contains("alpha below 16/255"));
    }
}

#[test]
fn maxce1_refuses_uncovered_geometry_schema_and_resources() {
    let wrong_name = [
        ("e_fShininess0", 0),
        (DIFFUSE, 2),
        (GLOSS, 0),
        ("e_TextureEnvironment0", 2),
        ("e_fEnvMapStrength0", 0),
    ];
    for (props, version, gloss, env, refusal) in [
        (PROPERTIES, 3, 0.5, Some(png()), "version 2 model"),
        (PROPERTIES, 2, f32::NAN, Some(png()), "e_fGloss0"),
        (PROPERTIES, 2, 1.01, Some(png()), "e_fGloss0"),
        (&wrong_name, 2, 0.5, Some(png()), "wrong-kind"),
        (PROPERTIES, 2, 0.5, None, "env.png"),
        (
            PROPERTIES,
            2,
            0.5,
            Some(vec![0; 12]),
            "validate required image",
        ),
    ] {
        let f = fixture(props, version, gloss, diffuse(68, false), env);
        assert!(
            format!("{:#}", f.load().unwrap_err()).contains(refusal),
            "{refusal}"
        );
    }
}
