use eqoxide_asset_server::static_scene::*;
use glam::{Mat4, Quat, Vec3};

const REVISION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
fn scene() -> StaticScene {
    StaticScene {
        meshes: vec![StaticMesh {
            name: "authored".into(),
            positions: vec![[1., 2., 3.], [4., 2., 3.], [1., 6., 3.]],
            normals: vec![[0., 0., 1.]; 3],
            uvs: vec![[0., 0.], [1., 0.], [0., 1.]],
            primitives: vec![
                StaticPrimitive {
                    indices: vec![0, 1, 2],
                    material_index: 0,
                    colors: Some(vec![[0.2, 0.4, 0.6, 0.8]; 3]),
                },
                StaticPrimitive {
                    indices: vec![0, 1, 2],
                    material_index: 0,
                    colors: None,
                },
            ],
        }],
        materials: vec![StaticMaterial {
            name: "tinted".into(),
            base_color: [0.3, 0.5, 0.7, 0.4],
            texture_index: None,
            alpha_mode: StaticAlphaMode::Mask { cutoff: 0.371 },
            double_sided: false,
        }],
        textures: vec![],
        instances: vec![
            StaticInstance {
                mesh_index: 0,
                matrix: Mat4::from_scale_rotation_translation(
                    Vec3::splat(2.),
                    Quat::from_rotation_x(0.7),
                    Vec3::new(13., 17., 19.),
                )
                .to_cols_array_2d(),
            },
            StaticInstance {
                mesh_index: 0,
                matrix: Mat4::IDENTITY.to_cols_array_2d(),
            },
        ],
    }
}
fn approx(a: [f32; 3], b: [f32; 3]) {
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < 1e-4, "{a:?} != {b:?}");
    }
}
fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(1, 1)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn asymmetric_instances_map_positions_normals_and_preserve_ccw() {
    let scene = scene();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    write_static_visual(&scene, REVISION, &path).unwrap();
    let (doc, bufs, _) = gltf::import(&path).unwrap();
    assert_eq!(doc.meshes().count(), 1);
    assert_eq!(doc.nodes().count(), 2);
    let p = doc.meshes().next().unwrap().primitives().next().unwrap();
    let r = p.reader(|b| Some(&bufs[b.index()]));
    let positions: Vec<_> = r.read_positions().unwrap().collect();
    let normals: Vec<_> = r.read_normals().unwrap().collect();
    let indices: Vec<_> = r.read_indices().unwrap().into_u32().collect();
    assert_eq!(indices, vec![0, 1, 2]);
    approx(positions[0], [1., 3., -2.]);
    approx(normals[0], [0., 1., 0.]);
    for (i, node) in doc.nodes().enumerate() {
        assert_eq!(node.mesh().unwrap().index(), 0);
        let output = Mat4::from_cols_array_2d(&node.transform().matrix());
        let input = Mat4::from_cols_array_2d(&scene.instances[i].matrix);
        for (p, original) in positions.iter().zip(&scene.meshes[0].positions) {
            let v = input.transform_point3(Vec3::from_array(*original));
            approx(
                output.transform_point3(Vec3::from_array(*p)).to_array(),
                [v.x, v.z, -v.y],
            );
        }
        let n = input.transform_vector3(Vec3::Z).normalize();
        approx(
            output
                .transform_vector3(Vec3::from_array(normals[0]))
                .normalize()
                .to_array(),
            [n.x, n.z, -n.y],
        );
        let a = output.transform_point3(Vec3::from_array(positions[0]));
        let b = output.transform_point3(Vec3::from_array(positions[1]));
        let c = output.transform_point3(Vec3::from_array(positions[2]));
        assert!(
            (b - a)
                .cross(c - a)
                .dot(output.transform_vector3(Vec3::from_array(normals[0])))
                > 0.
        );
    }
}
#[test]
fn normalized_materials_colors_and_header_survive_real_glb() {
    let mut s = scene();
    s.textures.push(StaticTexture {
        name: "pixel".into(),
        png_bytes: png(),
    });
    s.materials[0].texture_index = Some(0);
    s.materials.push(StaticMaterial {
        name: "blend".into(),
        base_color: [0.1, 0.2, 0.3, 0.6],
        texture_index: None,
        alpha_mode: StaticAlphaMode::Blend,
        double_sided: true,
    });
    s.meshes[0].primitives[1].material_index = 1;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    let req = write_static_visual(&s, REVISION, &path).unwrap();
    assert_eq!(req.reader_version, 2);
    assert_eq!(req.capabilities, vec!["static-visual-v1", "vertex-rgba-v1"]);
    let (doc, bufs, images) = gltf::import(&path).unwrap();
    assert_eq!(images.len(), 1);
    let materials: Vec<_> = doc.materials().collect();
    assert_eq!(
        materials[0].pbr_metallic_roughness().base_color_factor(),
        s.materials[0].base_color
    );
    assert_eq!(materials[0].alpha_cutoff(), Some(0.371));
    assert_eq!(materials[0].alpha_mode(), gltf::material::AlphaMode::Mask);
    assert!(!materials[0].double_sided());
    assert!(materials[0]
        .pbr_metallic_roughness()
        .base_color_texture()
        .is_some());
    assert_eq!(
        materials[1].pbr_metallic_roughness().base_color_factor(),
        s.materials[1].base_color
    );
    assert_eq!(materials[1].alpha_mode(), gltf::material::AlphaMode::Blend);
    assert!(materials[1].double_sided());
    let ps: Vec<_> = doc.meshes().next().unwrap().primitives().collect();
    let colors: Vec<_> = ps[0]
        .reader(|b| Some(&bufs[b.index()]))
        .read_colors(0)
        .unwrap()
        .into_rgba_f32()
        .collect();
    assert_eq!(colors, s.meshes[0].primitives[0].colors.clone().unwrap());
    assert!(ps[1].get(&gltf::Semantic::Colors(0)).is_none());
    let glb = gltf::binary::Glb::from_slice(&std::fs::read(path).unwrap())
        .unwrap()
        .json
        .into_owned();
    let json: serde_json::Value = serde_json::from_slice(&glb).unwrap();
    assert_eq!(json["asset"]["generator"], "eqoxide-static-visual-v1");
    let h = &json["extras"]["eqoxideAsset"];
    assert_eq!(h["schemaVersion"], 1);
    assert_eq!(h["role"], "visual");
    assert_eq!(h["coordinateProfile"], "eqoxide-static-y-up-v1");
    assert_eq!(h["unitScale"], 1.0);
    assert_eq!(h["bakeRevision"], REVISION);
    assert_eq!(h["requirements"], serde_json::to_value(req).unwrap());
}
#[test]
fn malformed_scenes_preserve_last_good_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    let base = scene();
    write_static_visual(&base, REVISION, &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    let mutations: Vec<Box<dyn Fn(&mut StaticScene)>> = vec![
        Box::new(|s| s.instances.clear()),
        Box::new(|s| s.meshes.clear()),
        Box::new(|s| s.meshes[0].positions.clear()),
        Box::new(|s| s.meshes[0].normals.pop().map(|_| ()).unwrap()),
        Box::new(|s| s.meshes[0].uvs[0][0] = f32::NAN),
        Box::new(|s| s.meshes[0].positions[0][0] = f32::INFINITY),
        Box::new(|s| s.meshes[0].normals[0] = [0.; 3]),
        Box::new(|s| s.meshes[0].normals[0] = [0., 0., 2.]),
        Box::new(|s| s.meshes[0].primitives.clear()),
        Box::new(|s| s.meshes[0].primitives[0].indices.clear()),
        Box::new(|s| s.meshes[0].primitives[0].indices.push(0)),
        Box::new(|s| s.meshes[0].primitives[0].indices[0] = 3),
        Box::new(|s| s.meshes[0].primitives[0].material_index = 1),
        Box::new(|s| s.instances[0].mesh_index = 1),
        Box::new(|s| s.materials[0].texture_index = Some(0)),
        Box::new(|s| s.materials[0].base_color[0] = 1.1),
        Box::new(|s| s.materials[0].alpha_mode = StaticAlphaMode::Mask { cutoff: f32::NAN }),
        Box::new(|s| {
            s.meshes[0].primitives[0]
                .colors
                .as_mut()
                .unwrap()
                .pop()
                .map(|_| ())
                .unwrap()
        }),
        Box::new(|s| s.meshes[0].primitives[0].colors.as_mut().unwrap()[0][0] = -0.1),
        Box::new(|s| {
            s.textures.push(StaticTexture {
                name: "bad".into(),
                png_bytes: vec![1, 2, 3],
            })
        }),
        Box::new(|s| s.instances[0].matrix[0][0] = f32::NAN),
        Box::new(|s| {
            s.instances[0].matrix = Mat4::from_scale(Vec3::new(1., 2., 1.)).to_cols_array_2d()
        }),
        Box::new(|s| {
            s.instances[0].matrix = Mat4::from_scale(Vec3::new(-1., 1., 1.)).to_cols_array_2d()
        }),
        Box::new(|s| s.instances[0].matrix = Mat4::ZERO.to_cols_array_2d()),
        Box::new(|s| s.instances[0].matrix[0][3] = 0.1),
        Box::new(|s| {
            s.instances[0].matrix = Mat4::IDENTITY.to_cols_array_2d();
            s.instances[0].matrix[1][0] = 0.1;
        }),
        Box::new(|s| {
            s.instances[0].matrix = Mat4::from_scale(Vec3::splat(1e30)).to_cols_array_2d();
            s.meshes[0].positions[0] = [1e30; 3];
        }),
    ];
    for (i, mutate) in mutations.iter().enumerate() {
        let mut s = base.clone();
        mutate(&mut s);
        assert!(
            write_static_visual(&s, REVISION, &path).is_err(),
            "mutation {i} accepted"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            original,
            "mutation {i} replaced output"
        );
    }
    for revision in [
        "",
        "abc",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
    ] {
        assert!(write_static_visual(&base, revision, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}
#[test]
fn deterministic_authored_scene_without_colors_requires_only_baseline() {
    let mut s = scene();
    for p in &mut s.meshes[0].primitives {
        p.colors = None;
    }
    s.materials[0].alpha_mode = StaticAlphaMode::Opaque;
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.glb");
    let b = dir.path().join("b.glb");
    assert_eq!(
        write_static_visual(&s, REVISION, &a).unwrap().capabilities,
        vec!["static-visual-v1"]
    );
    write_static_visual(&s.clone(), REVISION, &b).unwrap();
    assert_eq!(std::fs::read(a).unwrap(), std::fs::read(b).unwrap());
}

#[test]
fn oversized_png_and_malformed_full_decode_preserve_output() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.glb");
    let mut scene = scene();
    let mut png_bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(8193, 1)
        .write_to(&mut png_bytes, image::ImageFormat::Png)
        .unwrap();
    scene.textures.push(StaticTexture {
        name: "wide".into(),
        png_bytes: png_bytes.into_inner(),
    });
    std::fs::write(&path, b"last good").unwrap();
    assert!(write_static_visual(&scene, REVISION, &path)
        .unwrap_err()
        .to_string()
        .contains("PNG"));
    assert_eq!(std::fs::read(&path).unwrap(), b"last good");
    // A valid IHDR alone is insufficient: validate the compressed pixel stream as well.
    scene.textures[0].png_bytes = png();
    scene.textures[0].png_bytes.truncate(40);
    assert!(write_static_visual(&scene, REVISION, &path).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"last good");
}

#[test]
fn affine_uniform_scale_validation_is_stable_across_valid_magnitudes() {
    let dir = tempfile::tempdir().unwrap();
    for scale in [1e-6, 1.0, 1e6] {
        let mut scene = scene();
        scene.instances[0].matrix = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            Quat::from_rotation_y(1.1),
            Vec3::new(2., 3., 4.),
        )
        .to_cols_array_2d();
        let path = dir.path().join("scale.glb");
        write_static_visual(&scene, REVISION, &path).unwrap();
        let glb = gltf::Gltf::open(path).unwrap();
        let matrix = Mat4::from_cols_array_2d(&glb.nodes().next().unwrap().transform().matrix());
        let lengths = [
            matrix.x_axis.truncate().length(),
            matrix.y_axis.truncate().length(),
            matrix.z_axis.truncate().length(),
        ];
        assert!(lengths
            .into_iter()
            .all(|length| (length / scale - 1.).abs() < 1e-5));
    }
}

#[test]
fn converted_world_overflow_rejects_even_if_source_order_is_finite() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.glb");
    std::fs::write(&path, b"last good").unwrap();
    let mut scene = scene();
    let a = Vec3::new(0.7, 0.02_f32.sqrt(), 0.7);
    let b = Vec3::new(1. / 2.0_f32.sqrt(), 0., -1. / 2.0_f32.sqrt());
    let c = a.cross(b);
    let matrix = Mat4::from_cols_array_2d(&[
        [a.x, b.x, c.x, 0.],
        [a.y, b.y, c.y, 0.],
        [a.z, b.z, c.z, 0.],
        [0., 0., 0., 1.],
    ]);
    let k = 0.78 * f32::MAX;
    scene.meshes[0].positions[0] = [k, -k, k];
    scene.instances[0].matrix = matrix.to_cols_array_2d();
    assert!(matrix
        .transform_point3(Vec3::from_array(scene.meshes[0].positions[0]))
        .is_finite());
    let error = write_static_visual(&scene, REVISION, &path).unwrap_err();
    assert!(error.to_string().contains("converted bounds"), "{error:#}");
    assert_eq!(std::fs::read(path).unwrap(), b"last good");
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32fast::hash(&out[4..]).to_be_bytes());
    out
}

fn animated_png(original: &[u8]) -> Vec<u8> {
    let control = |sequence: u32| {
        let mut data = Vec::new();
        for n in [sequence, 1, 1, 0, 0] {
            data.extend_from_slice(&n.to_be_bytes());
        }
        data.extend_from_slice(&1u16.to_be_bytes());
        data.extend_from_slice(&10u16.to_be_bytes());
        data.extend_from_slice(&[0, 0]);
        png_chunk(b"fcTL", &data)
    };
    let mut out = original[..33].to_vec();
    let mut animation = 2u32.to_be_bytes().to_vec();
    animation.extend_from_slice(&0u32.to_be_bytes());
    out.extend(png_chunk(b"acTL", &animation));
    out.extend(control(0));
    out.extend_from_slice(&original[33..original.len() - 12]);
    out.extend(control(1));
    let mut frame_data = 2u32.to_be_bytes().to_vec();
    let mut offset = 33;
    while offset < original.len() - 12 {
        let len = u32::from_be_bytes(original[offset..offset + 4].try_into().unwrap()) as usize;
        if &original[offset + 4..offset + 8] == b"IDAT" {
            frame_data.extend_from_slice(&original[offset + 8..offset + 8 + len]);
        }
        offset += len + 12;
    }
    out.extend(png_chunk(b"fdAT", &frame_data));
    out.extend_from_slice(&original[original.len() - 12..]);
    out
}

#[test]
fn incomplete_crc_damaged_or_animated_png_preserves_last_good() {
    let original_png = png();
    let missing_end = original_png[..original_png.len() - 12].to_vec();
    let mut trailing = original_png.clone();
    trailing.extend_from_slice(b"junk");
    let mut bad_crc = original_png.clone();
    bad_crc[29] ^= 1;
    let animation = animated_png(&original_png);
    // This is a real two-frame APNG, not an arbitrary invalid image.
    let reader = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&animation)).unwrap();
    assert!(reader.is_apng().unwrap());
    assert!(image::load_from_memory_with_format(&animation, image::ImageFormat::Png).is_ok());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    write_static_visual(&scene(), REVISION, &path).unwrap();
    let last_good = std::fs::read(&path).unwrap();
    for (label, payload) in [
        ("missing IEND", missing_end),
        ("trailing data", trailing),
        ("bad CRC", bad_crc),
        ("APNG", animation),
    ] {
        let mut s = scene();
        s.textures.push(StaticTexture {
            name: "image".into(),
            png_bytes: payload,
        });
        s.materials[0].texture_index = Some(0);
        assert!(
            write_static_visual(&s, REVISION, &path).is_err(),
            "accepted {label}"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            last_good,
            "replaced output for {label}"
        );
    }
}

#[cfg(unix)]
#[test]
fn public_writer_publishes_readable_fresh_and_replacement_artifacts() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    let mut scene = scene();
    write_static_visual(&scene, REVISION, &path).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    gltf::Gltf::open(&path).unwrap();
    let first = std::fs::read(&path).unwrap();

    // Replacement must establish the publication mode, regardless of the old mode.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    scene.materials[0].base_color[0] = 0.9;
    write_static_visual(&scene, REVISION, &path).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    gltf::Gltf::open(&path).unwrap();
    let last_good = std::fs::read(&path).unwrap();
    assert_ne!(last_good, first);

    scene.meshes[0].positions[0][0] = f32::NAN;
    assert!(write_static_visual(&scene, REVISION, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), last_good);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn public_writer_bounds_complete_png_chunk_count_without_replacing_output() {
    let original = png();
    let mut offset = 8;
    let mut original_chunks = 0;
    while offset < original.len() {
        let len = u32::from_be_bytes(original[offset..offset + 4].try_into().unwrap()) as usize;
        offset += len + 12;
        original_chunks += 1;
    }
    // Unknown, private, ancillary chunks are legal and ignored by the decoder.
    // Empty data keeps the complete 100,000-chunk image around 1.2 MiB.
    let ancillary = png_chunk(b"vpAg", &[]);
    let mut at_limit = original[..original.len() - 12].to_vec();
    for _ in original_chunks..100_000 {
        at_limit.extend_from_slice(&ancillary);
    }
    at_limit.extend_from_slice(&original[original.len() - 12..]);
    assert!(at_limit.len() < 2 * 1024 * 1024);
    image::load_from_memory_with_format(&at_limit, image::ImageFormat::Png).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    let mut scene = scene();
    scene.textures.push(StaticTexture {
        name: "boundary".into(),
        png_bytes: at_limit,
    });
    scene.materials[0].texture_index = Some(0);
    write_static_visual(&scene, REVISION, &path).unwrap();
    let last_good = std::fs::read(&path).unwrap();
    gltf::Gltf::open(&path).unwrap();

    let end = scene.textures[0].png_bytes.len() - 12;
    scene.textures[0].png_bytes.splice(end..end, ancillary);
    let error = write_static_visual(&scene, REVISION, &path).unwrap_err();
    assert!(
        format!("{error:#}").contains("excessive PNG chunk count"),
        "{error:#}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), last_good);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn failed_publication_preserves_destination_and_removes_staging_file() {
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("scene.glb");
    std::fs::create_dir(&destination).unwrap();
    let sentinel = destination.join("existing");
    std::fs::write(&sentinel, b"last good").unwrap();
    let error = write_static_visual(&scene(), REVISION, &destination).unwrap_err();
    assert!(
        error.to_string().contains("publish static visual"),
        "{error:#}"
    );
    drop(error);
    assert_eq!(std::fs::read(sentinel).unwrap(), b"last good");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

fn glb_json(path: &std::path::Path) -> serde_json::Value {
    let bytes = std::fs::read(path).unwrap();
    let glb = gltf::binary::Glb::from_slice(&bytes).unwrap();
    serde_json::from_slice(&glb.json).unwrap()
}

#[test]
fn modern_policy_serializes_scalar_intent_and_reports_provenance() {
    let mut s = scene();
    for name in ["smooth dielectric", "rough metal", "smooth metal", "unlit"] {
        let mut material = s.materials[0].clone();
        material.name = name.into();
        s.materials.push(material);
    }
    let mut policy = StaticMaterialPolicy::default();
    for (index, surface) in [
        (
            1,
            StaticSurfaceModel::Pbr {
                metallic: 0.,
                roughness: 0.08,
            },
        ),
        (
            2,
            StaticSurfaceModel::Pbr {
                metallic: 1.,
                roughness: 0.8,
            },
        ),
        (
            3,
            StaticSurfaceModel::Pbr {
                metallic: 1.,
                roughness: 0.08,
            },
        ),
        (4, StaticSurfaceModel::Unlit),
    ] {
        policy.overrides.insert(index, surface);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("modern.glb");
    let report = write_static_visual_with_material_policy(&s, &policy, REVISION, &path).unwrap();
    assert_eq!(report.requirements.reader_version, 2);
    assert_eq!(
        report.requirements.capabilities,
        [
            "pbr-metallic-roughness-factors-v1",
            "static-visual-v1",
            "vertex-rgba-v1"
        ]
    );
    assert_eq!(report.materials.len(), 5);
    assert_eq!(
        report.materials[0].source,
        StaticMaterialPolicySource::Default
    );
    assert_eq!(
        report.materials[0].surface,
        StaticSurfaceModel::Pbr {
            metallic: 0.,
            roughness: 1.
        }
    );
    for (index, material) in report.materials.iter().enumerate() {
        assert_eq!(material.material_index, index);
        if index > 0 {
            assert_eq!(material.source, StaticMaterialPolicySource::Override);
        }
    }
    let json = glb_json(&path);
    assert_eq!(
        json["extras"]["eqoxideAsset"]["requirements"],
        serde_json::to_value(&report.requirements).unwrap()
    );
    for (index, (metallic, roughness)) in [(0., 1.), (0., 0.08), (1., 0.8), (1., 0.08)]
        .into_iter()
        .enumerate()
    {
        let pbr = &json["materials"][index]["pbrMetallicRoughness"];
        assert!((pbr["metallicFactor"].as_f64().unwrap() - metallic).abs() < 1e-6);
        assert!((pbr["roughnessFactor"].as_f64().unwrap() - roughness).abs() < 1e-6);
        assert!(json["materials"][index].get("extensions").is_none());
    }
    assert_eq!(
        json["materials"][4]["extensions"]["KHR_materials_unlit"],
        serde_json::json!({})
    );
    assert_eq!(
        json["extensionsUsed"],
        serde_json::json!(["KHR_materials_unlit"])
    );
    assert_eq!(
        json["extensionsRequired"],
        serde_json::json!(["KHR_materials_unlit"])
    );
    // Reopen the real GLB through the standard parser (without extension support flags).
    let parsed = gltf::Gltf::from_slice_without_validation(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        parsed
            .materials()
            .nth(3)
            .unwrap()
            .pbr_metallic_roughness()
            .metallic_factor(),
        1.
    );
}

#[test]
fn every_modern_profile_requires_capability_even_neutral_or_all_unlit() {
    let mut s = scene();
    for primitive in &mut s.meshes[0].primitives {
        primitive.colors = None;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("modern.glb");
    for surface in [
        StaticSurfaceModel::Pbr {
            metallic: 0.,
            roughness: 1.,
        },
        StaticSurfaceModel::Unlit,
    ] {
        let policy = StaticMaterialPolicy {
            default: surface,
            overrides: Default::default(),
        };
        let report =
            write_static_visual_with_material_policy(&s, &policy, REVISION, &path).unwrap();
        assert_eq!(
            report.requirements.capabilities,
            ["pbr-metallic-roughness-factors-v1", "static-visual-v1"]
        );
        let json = glb_json(&path);
        assert_eq!(
            json.get("extensionsUsed").is_some(),
            surface == StaticSurfaceModel::Unlit
        );
        assert_eq!(
            json.get("extensionsRequired").is_some(),
            surface == StaticSurfaceModel::Unlit
        );
    }
}

#[test]
fn invalid_material_policy_checks_unused_entries_and_preserves_previous_file() {
    let mut s = scene();
    s.materials.push(s.materials[0].clone()); // Unused materials still participate in policy validation.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.glb");
    write_static_visual(&s, REVISION, &path).unwrap();
    let original = std::fs::read(&path).unwrap();
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 1.01] {
        for surface in [
            StaticSurfaceModel::Pbr {
                metallic: value,
                roughness: 1.,
            },
            StaticSurfaceModel::Pbr {
                metallic: 0.,
                roughness: value,
            },
        ] {
            for policy in [
                StaticMaterialPolicy {
                    default: surface,
                    overrides: Default::default(),
                },
                StaticMaterialPolicy {
                    overrides: std::collections::BTreeMap::from([(1, surface)]),
                    ..Default::default()
                },
                StaticMaterialPolicy {
                    default: surface,
                    overrides: std::collections::BTreeMap::from([
                        (0, StaticSurfaceModel::Unlit),
                        (1, StaticSurfaceModel::Unlit),
                    ]),
                },
            ] {
                assert!(
                    write_static_visual_with_material_policy(&s, &policy, REVISION, &path).is_err()
                );
                assert_eq!(std::fs::read(&path).unwrap(), original);
                assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
            }
        }
    }
    for index in [s.materials.len(), usize::MAX] {
        let mut policy = StaticMaterialPolicy::default();
        policy.overrides.insert(index, StaticSurfaceModel::Unlit);
        assert!(write_static_visual_with_material_policy(&s, &policy, REVISION, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }
}

#[test]
fn modern_lit_blend_refuses_but_explicit_unlit_and_legacy_preserve_coverage() {
    let mut s = scene();
    s.materials[0].alpha_mode = StaticAlphaMode::Blend;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scene.glb");
    write_static_visual(&s, REVISION, &path).unwrap();
    let legacy = std::fs::read(&path).unwrap();
    let error = write_static_visual_with_material_policy(
        &s,
        &StaticMaterialPolicy::default(),
        REVISION,
        &path,
    )
    .unwrap_err();
    assert!(error.to_string().contains("BLEND"), "{error:#}");
    assert_eq!(std::fs::read(&path).unwrap(), legacy);
    let policy = StaticMaterialPolicy {
        default: StaticSurfaceModel::Unlit,
        overrides: Default::default(),
    };
    write_static_visual_with_material_policy(&s, &policy, REVISION, &path).unwrap();
    let json = glb_json(&path);
    assert_eq!(json["materials"][0]["alphaMode"], "BLEND");
    for channel in 0..4 {
        assert!(
            (json["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"][channel]
                .as_f64()
                .unwrap()
                - f64::from(s.materials[0].base_color[channel]))
            .abs()
                < 1e-7
        );
    }
}

#[test]
fn modern_pbr_endpoints_are_valid_without_clamping_or_unlit_declarations() {
    let policy = StaticMaterialPolicy {
        default: StaticSurfaceModel::Pbr {
            metallic: 1.,
            roughness: 0.,
        },
        overrides: Default::default(),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("endpoints.glb");
    write_static_visual_with_material_policy(&scene(), &policy, REVISION, &path).unwrap();
    let json = glb_json(&path);
    assert_eq!(
        json["materials"][0]["pbrMetallicRoughness"]["metallicFactor"],
        1.
    );
    assert_eq!(
        json["materials"][0]["pbrMetallicRoughness"]["roughnessFactor"],
        0.
    );
    assert!(json.get("extensionsUsed").is_none());
    assert!(json.get("extensionsRequired").is_none());
}

#[allow(dead_code)]
mod png_stream_fixture {
    include!("support/png_stream.rs");
}

#[test]
fn static_writer_refuses_extra_inflated_png_bytes_and_preserves_old_output() {
    let mut scene = scene();
    let mut raw = vec![0; 18];
    raw.extend_from_slice(b"JUNK");
    scene.textures.push(StaticTexture {
        name: "extra inflated".into(),
        png_bytes: png_stream_fixture::png(2, 2, 8, 6, 0, &raw, &[]),
    });
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("scene.glb");
    std::fs::write(&output, b"PNG143 old output").unwrap();
    assert!(write_static_visual(&scene, REVISION, &output).is_err());
    assert_eq!(std::fs::read(output).unwrap(), b"PNG143 old output");
}

#[test]
fn static_writer_preserves_png_legal_compressed_padding_and_adam7() {
    for (label, image) in [
        (
            "compressed padding",
            png_stream_fixture::png(2, 2, 8, 6, 0, &[0; 18], &[0; 4]),
        ),
        (
            "Adam7 RGBA8",
            png_stream_fixture::png(2, 2, 8, 6, 1, &[0; 19], &[]),
        ),
        (
            "Adam7 RGB16",
            png_stream_fixture::png(3, 5, 16, 2, 1, &[0; 100], &[]),
        ),
        (
            "narrow Adam7 gray1",
            png_stream_fixture::png(1, 17, 1, 0, 1, &[0; 34], &[]),
        ),
        (
            "palette1",
            png_stream_fixture::png(2, 2, 1, 3, 0, &[0; 4], &[]),
        ),
    ] {
        let mut scene = scene();
        scene.textures.push(StaticTexture {
            name: label.into(),
            png_bytes: image.clone(),
        });
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("scene.glb");
        write_static_visual(&scene, REVISION, &output).unwrap();
        assert!(image::load_from_memory(&image).is_ok(), "{label}");
    }
}

#[test]
fn static_writer_keeps_native_gray_and_rgb16_quota_boundaries() {
    for (color, height, accept) in [(0u8, 8192u32, true), (2, 1365, true), (2, 1366, false)] {
        let image = if color == 0 {
            image::DynamicImage::ImageLuma8(image::GrayImage::new(8192, height))
        } else {
            image::DynamicImage::ImageRgb16(image::ImageBuffer::<image::Rgb<u16>, Vec<u16>>::new(
                8192, height,
            ))
        };
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        drop(image);
        let mut scene = scene();
        scene.textures.push(StaticTexture {
            name: "native channel boundary".into(),
            png_bytes: bytes.into_inner(),
        });
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("scene.glb");
        let result = write_static_visual(&scene, REVISION, &output);
        assert_eq!(
            result.is_ok(),
            accept,
            "color{color}/height{height}: {result:?}"
        );
    }
}

#[test]
fn coverage_base_color_blends_in_linear_light_in_layer_order() {
    use eqoxide_asset_server::source_material::coverage::{bake_base_color, CoverageLayer};
    use image::{GrayImage, RgbImage};

    let base = RgbImage::from_raw(2, 2, vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 10, 90, 220]).unwrap();
    let lower =
        RgbImage::from_raw(2, 2, vec![255, 255, 255, 255, 0, 0, 255, 0, 0, 1, 2, 3]).unwrap();
    let upper =
        RgbImage::from_raw(2, 2, vec![0, 0, 0, 0, 255, 0, 0, 255, 0, 255, 255, 255]).unwrap();
    let lower_mask = GrayImage::from_raw(2, 2, vec![128, 255, 128, 0]).unwrap();
    let upper_mask = GrayImage::from_raw(2, 2, vec![0, 255, 128, 0]).unwrap();
    let below = CoverageLayer {
        color: &lower,
        coverage: &lower_mask,
    };
    let above = CoverageLayer {
        color: &upper,
        coverage: &upper_mask,
    };
    let render = |layers: &[CoverageLayer<'_>]| {
        let texture = bake_base_color("matte terrain", &base, layers).unwrap();
        image::load_from_memory(&texture.png_bytes)
            .unwrap()
            .into_rgb8()
    };
    let forward = render(&[below, above]);
    assert_eq!(forward.dimensions(), (2, 2));
    assert_eq!(
        forward.into_raw(),
        [188, 188, 188, 0, 255, 0, 137, 188, 0, 10, 90, 220]
    );
    assert_eq!(render(&[above, below]).get_pixel(1, 0).0, [255, 0, 0]);
    assert_eq!(render(&[]), base);
}

#[test]
fn coverage_base_color_rejects_invalid_grids_and_excess_sample_work() {
    use eqoxide_asset_server::source_material::coverage::{bake_base_color, CoverageLayer};
    use image::{GrayImage, RgbImage};

    assert!(bake_base_color("empty", &RgbImage::new(0, 1), &[]).is_err());
    let base = RgbImage::new(1, 1);
    let mask = GrayImage::new(1, 1);
    let bad_color = RgbImage::new(1, 2);
    let bad_mask = GrayImage::new(2, 1);
    for layer in [
        CoverageLayer {
            color: &bad_color,
            coverage: &mask,
        },
        CoverageLayer {
            color: &base,
            coverage: &bad_mask,
        },
    ] {
        let error = bake_base_color("misaligned", &base, &[layer]).unwrap_err();
        assert!(error.to_string().contains("dimensions"), "{error:#}");
    }

    let color = RgbImage::new(256, 256);
    let mask = GrayImage::new(256, 256);
    let oversized = vec![
        CoverageLayer {
            color: &color,
            coverage: &mask
        };
        256
    ];
    let error = bake_base_color("too much work", &color, &oversized).unwrap_err();
    assert!(error.to_string().contains("sample budget"), "{error:#}");
}

#[test]
fn coverage_base_color_is_embedded_as_an_editable_pbr_texture() {
    use eqoxide_asset_server::source_material::coverage::{bake_base_color, CoverageLayer};
    use image::{GrayImage, Luma, Rgb, RgbImage};

    let black = RgbImage::from_pixel(1, 1, Rgb([0; 3]));
    let white = RgbImage::from_pixel(1, 1, Rgb([255; 3]));
    let mask = GrayImage::from_pixel(1, 1, Luma([128]));
    let texture = bake_base_color(
        "terrain base color",
        &black,
        &[CoverageLayer {
            color: &white,
            coverage: &mask,
        }],
    )
    .unwrap();
    let mut scene = scene();
    scene.materials[0].texture_index = Some(0);
    scene.materials[0].base_color = [1.; 4];
    scene.materials[0].alpha_mode = StaticAlphaMode::Opaque;
    scene.textures.push(texture);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("terrain.glb");
    write_static_visual_with_material_policy(
        &scene,
        &StaticMaterialPolicy::default(),
        REVISION,
        &path,
    )
    .unwrap();
    let (doc, _, images) = gltf::import(&path).unwrap();
    let material = doc.materials().next().unwrap();
    let pbr = material.pbr_metallic_roughness();
    let image = pbr.base_color_texture().unwrap().texture().source();
    assert_eq!(pbr.base_color_factor(), [1.; 4]);
    assert_eq!(pbr.metallic_factor(), 0.);
    assert_eq!(pbr.roughness_factor(), 1.);
    assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Opaque);
    let image = &images[image.index()];
    assert_eq!((image.width, image.height), (1, 1));
    assert_eq!(&image.pixels[..3], &[188, 188, 188]);
    assert!(glb_json(&path)["materials"][0].get("extensions").is_none());
}

#[test]
fn coverage_resampling_aligns_edge_centers_and_preserves_row_order() {
    use eqoxide_asset_server::source_material::coverage::{
        bake_base_color_with_resampled_coverage, CoverageLayer,
    };
    use image::{GrayImage, Rgb, RgbImage};

    let mask = GrayImage::from_raw(2, 2, vec![0, 255, 128, 64]).unwrap();
    let bake = |width, height| {
        let base = RgbImage::new(width, height);
        let white = RgbImage::from_pixel(width, height, Rgb([255; 3]));
        let texture = bake_base_color_with_resampled_coverage(
            "test",
            &base,
            &[CoverageLayer {
                color: &white,
                coverage: &mask,
            }],
        )
        .unwrap();
        image::load_from_memory(&texture.png_bytes)
            .unwrap()
            .into_rgb8()
            .pixels()
            .map(|rgb| {
                assert_eq!(rgb.0, [rgb[0]; 3]);
                rgb[0]
            })
            .collect::<Vec<_>>()
    };

    assert_eq!(
        bake(4, 3),
        [0, 156, 213, 255, 137, 165, 188, 207, 188, 173, 156, 137]
    );
    assert_eq!(bake(1, 1), [177]);
}

#[test]
fn coverage_resampling_retains_aligned_results_and_checks_mask_work() {
    use eqoxide_asset_server::source_material::coverage::{
        bake_base_color, bake_base_color_with_resampled_coverage, CoverageLayer,
    };
    use image::{GrayImage, Luma, Rgb, RgbImage};

    let base = RgbImage::new(2, 1);
    let white = RgbImage::from_pixel(2, 1, Rgb([255; 3]));
    let aligned = GrayImage::from_raw(2, 1, vec![96, 96]).unwrap();
    let constant = GrayImage::from_pixel(1, 1, Luma([96]));
    let expected = bake_base_color(
        "test",
        &base,
        &[CoverageLayer {
            color: &white,
            coverage: &aligned,
        }],
    )
    .unwrap();

    for coverage in [&aligned, &constant] {
        let texture = bake_base_color_with_resampled_coverage(
            "test",
            &base,
            &[CoverageLayer {
                color: &white,
                coverage,
            }],
        )
        .unwrap();
        assert_eq!(texture.png_bytes, expected.png_bytes);
    }
    let empty = GrayImage::new(0, 1);
    let invalid = [
        CoverageLayer {
            color: &white,
            coverage: &empty,
        },
        CoverageLayer {
            color: &RgbImage::new(3, 1),
            coverage: &aligned,
        },
    ];
    for layer in invalid {
        let error =
            bake_base_color_with_resampled_coverage("invalid", &base, &[layer]).unwrap_err();
        assert!(error.to_string().contains("dimensions"), "{error:#}");
    }
    let larger = RgbImage::new(2048, 2048);
    let error = bake_base_color_with_resampled_coverage(
        "too much work",
        &larger,
        &[CoverageLayer {
            color: &larger,
            coverage: &constant,
        }],
    )
    .unwrap_err();
    assert!(error.to_string().contains("sample budget"), "{error:#}");
}
