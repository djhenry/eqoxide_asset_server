use eqoxide_asset_server::static_scene::{
    write_static_visual_with_material_policy, write_static_visual_with_surface_profile,
    StaticAlphaMode, StaticInstance, StaticMaterial, StaticMaterialPolicy, StaticMaterialProfile,
    StaticMesh, StaticPrimitive, StaticScene, StaticSurfaceModel,
};
use serde_json::Value;

const REV: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
fn scene(alpha_mode: StaticAlphaMode) -> StaticScene {
    StaticScene {
        meshes: vec![StaticMesh {
            name: "triangle".into(),
            positions: vec![[0., 0., 0.], [2., 0., 0.], [0., 3., 0.]],
            normals: vec![[0., 0., 1.]; 3],
            uvs: vec![[0., 0.], [1., 0.], [0., 1.]],
            primitives: vec![StaticPrimitive {
                indices: vec![0, 1, 2],
                material_index: 0,
                colors: Some(vec![[0.8, 0.7, 0.6, 0.5]; 3]),
            }],
        }],
        materials: vec![StaticMaterial {
            name: "surface".into(),
            base_color: [0.4, 0.5, 0.6, 0.35],
            texture_index: None,
            alpha_mode,
            double_sided: true,
        }],
        textures: vec![],
        instances: vec![StaticInstance {
            mesh_index: 0,
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        }],
    }
}
fn chunks(path: &std::path::Path) -> (Value, Vec<u8>) {
    let b = std::fs::read(path).unwrap();
    assert_eq!(&b[..4], b"glTF");
    let n = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
    (
        serde_json::from_slice(&b[20..20 + n]).unwrap(),
        b[28 + n..].to_vec(),
    )
}
fn caps() -> Vec<&'static str> {
    vec![
        "pbr-metallic-roughness-blend-v1",
        "pbr-metallic-roughness-factors-v1",
        "static-visual-v1",
        "vertex-rgba-v1",
    ]
}
#[test]
fn hdr_profile_preserves_straight_rgba_and_explicit_requirements() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("hdr.glb");
    let s = scene(StaticAlphaMode::Blend);
    let report = write_static_visual_with_surface_profile(
        &s,
        &StaticMaterialPolicy::default(),
        StaticMaterialProfile::ScalarPbrHdrBlendV1,
        REV,
        &p,
    )
    .unwrap();
    assert_eq!(report.requirements.reader_version, 2);
    assert_eq!(report.requirements.capabilities, caps());
    let (j, _) = chunks(&p);
    let material = &j["materials"][0];
    assert_eq!(material["alphaMode"], "BLEND");
    for (actual, expected) in material["pbrMetallicRoughness"]["baseColorFactor"]
        .as_array()
        .unwrap()
        .iter()
        .zip(s.materials[0].base_color)
    {
        assert!((actual.as_f64().unwrap() - f64::from(expected)).abs() < 1e-7);
    }
    assert_eq!(
        j["extras"]["eqoxideAsset"]["requirements"]["capabilities"],
        serde_json::json!(caps())
    );
    assert_eq!(
        j["materials"][0]["pbrMetallicRoughness"]["metallicFactor"],
        0.0
    );
    assert_eq!(
        j["materials"][0]["pbrMetallicRoughness"]["roughnessFactor"],
        1.0
    );
}
#[test]
fn historical_profile_refuses_lit_blend_and_preserves_previous_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("old.glb");
    std::fs::write(&p, b"last-good").unwrap();
    let s = scene(StaticAlphaMode::Blend);
    let policy = StaticMaterialPolicy::default();
    let e = write_static_visual_with_material_policy(&s, &policy, REV, &p).unwrap_err();
    assert!(e.to_string().contains("material 0 PBR BLEND"));
    assert_eq!(std::fs::read(&p).unwrap(), b"last-good");
    assert!(write_static_visual_with_surface_profile(
        &s,
        &policy,
        StaticMaterialProfile::ScalarPbrV1,
        REV,
        &p
    )
    .is_err());
    assert_eq!(std::fs::read(&p).unwrap(), b"last-good");
}
#[test]
fn hdr_requirement_remains_explicit_for_all_unlit_or_opaque_content() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("surface.glb");
    for surface in [
        StaticSurfaceModel::Pbr {
            metallic: 0.,
            roughness: 1.,
        },
        StaticSurfaceModel::Unlit,
    ] {
        let policy = StaticMaterialPolicy {
            default: surface,
            ..StaticMaterialPolicy::default()
        };
        let s = scene(StaticAlphaMode::Opaque);
        let r = write_static_visual_with_surface_profile(
            &s,
            &policy,
            StaticMaterialProfile::ScalarPbrHdrBlendV1,
            REV,
            &p,
        )
        .unwrap();
        assert_eq!(r.requirements.capabilities, caps());
        let (j, _) = chunks(&p);
        assert_eq!(j["materials"][0]["alphaMode"], "OPAQUE");
        if surface == StaticSurfaceModel::Unlit {
            assert_eq!(
                j["extensionsRequired"],
                serde_json::json!(["KHR_materials_unlit"])
            );
        }
    }
}
#[test]
fn choosing_hdr_does_not_change_geometry_or_vertex_rgba_payload() {
    let d = tempfile::tempdir().unwrap();
    let old = d.path().join("old.glb");
    let new = d.path().join("hdr.glb");
    let s = scene(StaticAlphaMode::Opaque);
    let policy = StaticMaterialPolicy::default();
    let r = write_static_visual_with_material_policy(&s, &policy, REV, &old).unwrap();
    assert!(!r
        .requirements
        .capabilities
        .iter()
        .any(|c| c == "pbr-metallic-roughness-blend-v1"));
    write_static_visual_with_surface_profile(
        &s,
        &policy,
        StaticMaterialProfile::ScalarPbrHdrBlendV1,
        REV,
        &new,
    )
    .unwrap();
    let (a, bin_a) = chunks(&old);
    let (b, bin_b) = chunks(&new);
    assert_eq!(bin_a, bin_b);
    assert_eq!(a["materials"], b["materials"]);
    assert_eq!(a["meshes"], b["meshes"]);
    assert_eq!(a["nodes"], b["nodes"]);
}
#[test]
fn hdr_invalid_unused_material_policy_preserves_previous_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("old.glb");
    let mut s = scene(StaticAlphaMode::Blend);
    s.materials.push(s.materials[0].clone());
    for value in [f32::NAN, -0.1, 1.1] {
        let mut policy = StaticMaterialPolicy::default();
        policy.overrides.insert(
            1,
            StaticSurfaceModel::Pbr {
                metallic: value,
                roughness: 0.7,
            },
        );
        std::fs::write(&p, b"last-good").unwrap();
        assert!(write_static_visual_with_surface_profile(
            &s,
            &policy,
            StaticMaterialProfile::ScalarPbrHdrBlendV1,
            REV,
            &p
        )
        .is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"last-good");
    }
}

#[test]
fn writer_emits_core_material_emission_only_when_requested() {
    use eqoxide_asset_server::static_scene::{write_static_visual_with_emission, StaticEmission};
    let tmp = tempfile::tempdir().unwrap();
    let existing = tmp.path().join("existing.glb");
    let unchanged = tmp.path().join("unchanged.glb");
    let emitted = tmp.path().join("emissive.glb");
    let scene = scene(StaticAlphaMode::Blend);
    let policy = StaticMaterialPolicy::default();
    let profile = StaticMaterialProfile::ScalarPbrHdrBlendV1;
    write_static_visual_with_surface_profile(&scene, &policy, profile, REV, &existing).unwrap();
    write_static_visual_with_emission(
        &scene,
        &policy,
        profile,
        &Default::default(),
        REV,
        &unchanged,
    )
    .unwrap();
    assert_eq!(
        std::fs::read(&existing).unwrap(),
        std::fs::read(&unchanged).unwrap()
    );

    let emission = StaticEmission {
        factor: [0.5, 0.25, 0.],
        texture_index: None,
    };
    let report = write_static_visual_with_emission(
        &scene,
        &policy,
        profile,
        &[(0, emission)].into(),
        REV,
        &emitted,
    )
    .unwrap();
    assert!(report
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == "pbr-emission-v1"));
    let (doc, bin) = chunks(&emitted);
    assert_eq!(
        doc["extras"]["eqoxideAsset"]["requirements"]["capabilities"],
        serde_json::json!(report.requirements.capabilities)
    );
    assert_eq!(
        doc["materials"][0]["emissiveFactor"],
        serde_json::json!([0.5, 0.25, 0.])
    );
    assert!(doc["materials"][0].get("emissiveTexture").is_none());
    assert!(doc.get("extensionsUsed").is_none());
    assert_eq!(bin, chunks(&existing).1);
}

#[test]
fn writer_refuses_invalid_or_unlit_emission_before_replacing_output() {
    use eqoxide_asset_server::static_scene::{write_static_visual_with_emission, StaticEmission};
    let tmp = tempfile::tempdir().unwrap();
    let disk = tmp.path().join("keep.glb");
    let scene = scene(StaticAlphaMode::Opaque);
    let policy = StaticMaterialPolicy::default();
    let profile = StaticMaterialProfile::ScalarPbrV1;
    write_static_visual_with_surface_profile(&scene, &policy, profile, REV, &disk).unwrap();
    let expected = std::fs::read(&disk).unwrap();
    let lit = StaticEmission {
        factor: [1., 0., 0.],
        texture_index: None,
    };
    for (index, emission) in [
        (1, lit),
        (
            0,
            StaticEmission {
                factor: [f32::NAN, 0., 0.],
                ..lit
            },
        ),
        (
            0,
            StaticEmission {
                texture_index: Some(0),
                ..lit
            },
        ),
    ] {
        assert!(write_static_visual_with_emission(
            &scene,
            &policy,
            profile,
            &[(index, emission)].into(),
            REV,
            &disk
        )
        .is_err());
        assert_eq!(std::fs::read(&disk).unwrap(), expected);
    }
    let unlit = StaticMaterialPolicy {
        default: StaticSurfaceModel::Unlit,
        overrides: Default::default(),
    };
    assert!(write_static_visual_with_emission(
        &scene,
        &unlit,
        profile,
        &[(0, lit)].into(),
        REV,
        &disk
    )
    .is_err());
    assert_eq!(std::fs::read(&disk).unwrap(), expected);
}

#[test]
fn static_emission_can_share_the_base_color_texture_without_duplicate_payloads() {
    use eqoxide_asset_server::static_scene::{
        write_static_visual_with_emission, StaticEmission, StaticTexture,
    };
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("emissive.glb");
    let mut scene = scene(StaticAlphaMode::Opaque);
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(1, 1, image::Rgba([80, 128, 160, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    scene.textures.push(StaticTexture {
        name: "synthetic shared image".into(),
        png_bytes: png.into_inner(),
    });
    scene.materials[0].texture_index = Some(0);
    let emission = StaticEmission {
        factor: [0.5, 1., 0.25],
        texture_index: Some(0),
    };
    write_static_visual_with_emission(
        &scene,
        &Default::default(),
        StaticMaterialProfile::ScalarPbrV1,
        &[(0, emission)].into(),
        REV,
        &file,
    )
    .unwrap();
    let (doc, _) = chunks(&file);
    assert_eq!(
        doc["materials"][0]["emissiveTexture"],
        serde_json::json!({"index":0,"texCoord":0})
    );
    assert_eq!(
        doc["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["index"],
        0
    );
    assert_eq!(doc["textures"].as_array().unwrap().len(), 1);
    assert_eq!(doc["images"].as_array().unwrap().len(), 1);
    assert!(gltf::Gltf::open(&file).is_ok());
}

#[test]
fn writer_gates_uv0_normal_textures_and_preserves_existing_artifacts() {
    use eqoxide_asset_server::static_scene::{
        write_static_visual_with_pbr_bindings, StaticEmission, StaticNormalTexture,
        StaticPbrBindings, StaticTexture,
    };
    use std::collections::BTreeMap;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("normal.glb");
    let mut scene = scene(StaticAlphaMode::Opaque);
    let mut png = std::io::Cursor::new(Vec::new());
    let pixel = [204, 128, 230];
    image::RgbImage::from_pixel(1, 1, image::Rgb(pixel))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    scene.textures.push(StaticTexture {
        name: "authored normal".into(),
        png_bytes: png.into_inner(),
    });
    let policy = StaticMaterialPolicy::default();
    let profile = StaticMaterialProfile::ScalarPbrV1;
    write_static_visual_with_surface_profile(&scene, &policy, profile, REV, &file).unwrap();
    let plain = std::fs::read(&file).unwrap();
    let emit = |policy: &StaticMaterialPolicy,
                emission: &BTreeMap<usize, StaticEmission>,
                normal_textures: &BTreeMap<usize, StaticNormalTexture>| {
        write_static_visual_with_pbr_bindings(
            &scene,
            policy,
            profile,
            StaticPbrBindings {
                emission,
                normal_textures,
            },
            REV,
            &file,
        )
    };
    emit(&policy, &BTreeMap::new(), &BTreeMap::new()).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), plain);

    let normal = StaticNormalTexture {
        texture_index: 0,
        scale: 0.65,
    };
    let normal_textures = BTreeMap::from([(0, normal)]);
    let emission = BTreeMap::from([(
        0,
        StaticEmission {
            factor: [0.2, 0.1, 0.],
            texture_index: None,
        },
    )]);
    let report = emit(&policy, &emission, &normal_textures).unwrap();
    assert_eq!(
        report.requirements.capabilities,
        [
            "pbr-emission-v1",
            "pbr-metallic-roughness-factors-v1",
            "pbr-normal-texture-v1",
            "static-visual-v1",
            "vertex-rgba-v1"
        ]
    );
    let (json, _) = chunks(&file);
    assert!(json.get("extensionsUsed").is_none());
    assert_eq!(json["materials"][0]["emissiveFactor"][2], 0.);
    assert_eq!(
        json["extras"]["eqoxideAsset"]["requirements"]["capabilities"],
        serde_json::json!(report.requirements.capabilities)
    );
    let (document, _, images) = gltf::import(&file).unwrap();
    let material = document.materials().next().unwrap();
    let binding = material.normal_texture().unwrap();
    assert_eq!(binding.tex_coord(), 0);
    assert_eq!(binding.scale(), normal.scale);
    assert_eq!(images[binding.texture().source().index()].pixels, pixel);

    let last_good = std::fs::read(&file).unwrap();
    for (index, binding) in [
        (1, normal),
        (
            0,
            StaticNormalTexture {
                texture_index: 1,
                ..normal
            },
        ),
        (
            0,
            StaticNormalTexture {
                scale: f32::NAN,
                ..normal
            },
        ),
    ] {
        assert!(emit(&policy, &emission, &BTreeMap::from([(index, binding)])).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), last_good);
    }
    let unlit = StaticMaterialPolicy {
        default: StaticSurfaceModel::Unlit,
        ..Default::default()
    };
    let error = emit(&unlit, &BTreeMap::new(), &normal_textures).unwrap_err();
    assert!(error.to_string().contains("must use lit PBR"));
    assert_eq!(std::fs::read(&file).unwrap(), last_good);
}
