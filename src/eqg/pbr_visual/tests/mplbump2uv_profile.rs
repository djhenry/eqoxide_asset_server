use super::*;

const BUMP_SHADER: &str = "Opaque_MPLBump2UV.fx";
const GB_SHADER: &str = "Opaque_MPLGB2UV.fx";
const DIFFUSE: &str = "e_TextureDiffuse0";
const NORMAL: &str = "e_TextureNormal0";
const COVERAGE: &str = "e_TextureCoverage0";
const PROPERTIES: &[(&str, u32)] = &[(DIFFUSE, 2), (NORMAL, 2), (COVERAGE, 2)];
const UV0: [[f32; 2]; 3] = [[0., 0.], [1., 0.], [0., 1.]];
const UV1: [[f32; 2]; 3] = [[0.25, 0.75], [0.75, 0.5], [0.125, 1.5]];

fn source_model(shader: &str, properties: &[(&str, u32)], terrain: bool) -> Vec<u8> {
    let mut bytes = model_with_images(shader, properties, terrain, |name| match name {
        NORMAL => "normal.png",
        COVERAGE => "coverage.png",
        _ => "Asymmetric.PNG",
    });
    // The fixture has three v3 vertices followed by two 20-byte triangles.
    let vertices = bytes.len() - 2 * 20 - 3 * 44;
    for (index, uv) in UV1.into_iter().enumerate() {
        let offset = vertices + index * 44 + 36;
        bytes[offset..offset + 4].copy_from_slice(&uv[0].to_le_bytes());
        bytes[offset + 4..offset + 8].copy_from_slice(&uv[1].to_le_bytes());
    }
    bytes
}

fn image_bytes(rgba: [u8; 4]) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba(rgba))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn fixture(
    shader: &str,
    properties: &[(&str, u32)],
    normal: Option<Vec<u8>>,
    coverage: Option<Vec<u8>>,
) -> Fixture {
    let mut members = vec![
        ("terrain.ter".into(), source_model(shader, properties, true)),
        ("object.mod".into(), source_model(shader, properties, false)),
        ("Asymmetric.PNG".into(), png()),
    ];
    if let Some(bytes) = normal {
        members.push(("normal.png".into(), bytes));
    }
    if let Some(bytes) = coverage {
        members.push(("coverage.png".into(), bytes));
    }
    Fixture::members(members)
}

#[test]
fn mplbump2uv_preserves_auxiliary_inputs_and_bakes_opaque_uv0() {
    assert_opaque_uv0_export(BUMP_SHADER);
}

#[test]
fn mplgb2uv_preserves_auxiliary_inputs_and_bakes_opaque_uv0() {
    assert_opaque_uv0_export(GB_SHADER);
}

fn assert_opaque_uv0_export(shader: &str) {
    let diffuse = png();
    let normal = image_bytes([128, 128, 255, 1]);
    let coverage = image_bytes([23, 45, 67, 89]);
    let f = fixture(
        shader,
        PROPERTIES,
        Some(normal.clone()),
        Some(coverage.clone()),
    );
    let r = f.load().unwrap();
    let inventory = inventory(&f);
    assert_eq!(inventory.required_materials, 2);
    assert_eq!(inventory.unsupported_required_materials, 0);
    assert_eq!(inventory.readiness, "not-evaluated");

    assert_eq!(r.preserved_resources.len(), 3);
    for (mesh, source) in r.scene.meshes.iter().zip(&r.source.meshes) {
        assert_eq!(mesh.uvs, UV0);
        for (i, vertex) in source.vertices.iter().enumerate() {
            assert_eq!(vertex.uv0, UV0[i]);
            assert_eq!(vertex.uv1, Some(UV1[i]));
        }
    }
    for row in &r.report.materials {
        assert_eq!(row.coverage, "OPAQUE");
        assert!(row
            .decisions
            .iter()
            .any(|decision| decision.contains("UV1")));
        assert!(row.decisions.iter().any(|decision| decision
            .contains("normal/coverage/environment sampling; raw inputs retained")));
        for (property, (name, member, role, bytes, output)) in row.properties.iter().zip([
            (
                DIFFUSE,
                "Asymmetric.PNG",
                TextureRole::Diffuse,
                &diffuse,
                Some(0),
            ),
            (NORMAL, "normal.png", TextureRole::Normal, &normal, None),
            (
                COVERAGE,
                "coverage.png",
                TextureRole::Coverage,
                &coverage,
                None,
            ),
        ]) {
            assert_eq!((property.name.as_str(), property.kind), (name, 2));
            let index = property.resource_index.unwrap();
            let resource = &r.preserved_resources[index];
            assert_eq!(resource.exact_name, member);
            assert_eq!(&resource.bytes, bytes);
            assert_eq!(resource.uses.len(), 2);
            assert!(resource.uses.iter().all(|entry| entry.role == role));
            assert_eq!(r.report.resources[index].output_texture_index, output);
        }
    }

    let output = f._tmp.path().join("profile.glb");
    crate::static_scene::write_static_visual_with_surface_profile(
        &r.scene,
        &r.recommended_material_policy,
        crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
        &"0".repeat(64),
        &output,
    )
    .unwrap();
    let bytes = std::fs::read(output).unwrap();
    let gltf = gltf::Gltf::from_slice(&bytes).unwrap();
    assert_eq!(gltf.images().len(), 1);
    for material in gltf.materials() {
        let pbr = material.pbr_metallic_roughness();
        assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Opaque);
        assert!(!material.double_sided());
        assert!(material.normal_texture().is_none());
        assert_eq!(pbr.base_color_factor(), [1.; 4]);
        assert_eq!(pbr.metallic_factor(), 0.);
        assert_eq!(pbr.roughness_factor(), 1.);
        assert_eq!(pbr.base_color_texture().unwrap().tex_coord(), 0);
    }
    for mesh in gltf.meshes() {
        for primitive in mesh.primitives() {
            assert!(primitive.get(&gltf::Semantic::Colors(0)).is_none());
            let reader = primitive.reader(|_| gltf.blob.as_deref());
            assert_eq!(
                reader
                    .read_tex_coords(0)
                    .unwrap()
                    .into_f32()
                    .collect::<Vec<_>>(),
                UV0
            );
            assert!(reader.read_tex_coords(1).is_none());
        }
    }

    #[cfg(feature = "editable-visual")]
    crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
}

#[test]
fn mplbump2uv_requires_exact_shader_and_typed_property_set() {
    assert_exact_typed_schema(BUMP_SHADER);
}

#[test]
fn mplgb2uv_requires_exact_shader_and_typed_property_set() {
    assert_exact_typed_schema(GB_SHADER);
}

fn assert_exact_typed_schema(shader: &str) {
    let wrong_case = shader.replace(".fx", ".FX");
    for (candidate, props, diagnostic) in [
        (
            wrong_case.as_str(),
            PROPERTIES,
            "unsupported required shader",
        ),
        (
            shader,
            &[(DIFFUSE, 2), (NORMAL, 2)][..],
            "cardinality mismatch",
        ),
        (
            shader,
            &[
                (DIFFUSE, 2),
                (NORMAL, 2),
                (COVERAGE, 2),
                ("e_fCoverageScale0", 0),
            ][..],
            "cardinality mismatch",
        ),
        (
            shader,
            &[(DIFFUSE, 2), (NORMAL, 2), (NORMAL, 2)][..],
            "duplicate material property",
        ),
        (
            shader,
            &[(DIFFUSE, 2), (NORMAL, 2), (COVERAGE, 0)][..],
            "wrong-kind",
        ),
    ] {
        let f = fixture(candidate, props, Some(png()), Some(png()));
        assert_eq!(inventory(&f).unsupported_required_materials, 2);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[test]
fn mplbump2uv_still_validates_preserved_auxiliary_images() {
    assert_auxiliary_image_validation(BUMP_SHADER);
}

#[test]
fn mplgb2uv_still_validates_preserved_auxiliary_images() {
    assert_auxiliary_image_validation(GB_SHADER);
}

fn assert_auxiliary_image_validation(shader: &str) {
    for (normal, coverage, member, invalid) in [
        (None, Some(png()), "normal.png", false),
        (Some(png()), None, "coverage.png", false),
        (
            Some(b"broken PNG".to_vec()),
            Some(png()),
            "normal.png",
            true,
        ),
        (
            Some(png()),
            Some(b"broken PNG".to_vec()),
            "coverage.png",
            true,
        ),
    ] {
        let f = fixture(shader, PROPERTIES, normal, coverage);
        let inventory = inventory(&f);
        assert_eq!(inventory.unsupported_required_materials, 0);
        assert_eq!(inventory.readiness, "not-evaluated");
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(member), "{error}");
        if invalid {
            assert!(error.contains("validate required image"), "{error}");
        }
    }
}
