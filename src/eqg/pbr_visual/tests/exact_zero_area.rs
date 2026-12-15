use super::*;

const POSITIONS: [[f32; 3]; 8] = [
    [0., 0., 0.],
    [1., 0., 0.],
    [0., 1., 0.],
    [0., 0., -0.],
    [2., 0., 0.],
    [2., 0.000_000_01, 0.],
    [1., 1., 0.],
    [2., 2., 0.],
];
const TERRAIN_FACES: [[u32; 5]; 5] = [
    [0, 1, 2, 0, 0],
    [0, 1, 3, 1, 2],
    [0, 1, 4, 0, 1],
    [0, 3, 2, u32::MAX, 4],
    [0, 1, 5, 0, 0],
];
const OBJECT_FACES: [[u32; 5]; 3] = [[1, 2, 5, 0, 4], [0, 1, 4, u32::MAX, 4], [0, 3, 4, 0, 0]];

fn mesh(terrain: bool, faces: &[[u32; 5]], unknown: bool, normal_z: f32) -> Vec<u8> {
    let mut strings = Vec::new();
    let active = string(&mut strings, "active");
    let omitted = string(&mut strings, "omitted");
    let shader = string(&mut strings, "Opaque_MPLBasic.fx");
    let omitted_shader = string(&mut strings, "Future.fx");
    let property = string(&mut strings, "e_TextureDiffuse0");
    let image = string(&mut strings, "Asymmetric.PNG");
    let missing = string(&mut strings, "absent.png");

    let mut bytes = if terrain {
        b"EQGT".to_vec()
    } else {
        b"EQGM".to_vec()
    };
    for value in [
        3,
        strings.len() as u32,
        2,
        POSITIONS.len() as u32,
        faces.len() as u32,
    ] {
        word(&mut bytes, value);
    }
    if !terrain {
        word(&mut bytes, 0);
    }
    bytes.extend(strings);
    for row in [
        [18, active, shader, 1, property, 2, image],
        [
            29,
            omitted,
            if unknown { omitted_shader } else { shader },
            1,
            property,
            2,
            if unknown { missing } else { image },
        ],
    ] {
        for value in row {
            word(&mut bytes, value);
        }
    }
    for position in POSITIONS {
        for value in position.into_iter().chain([0., 0., normal_z]) {
            word(&mut bytes, value.to_bits());
        }
        word(&mut bytes, 0xffa1b2c3);
        for value in [0u32; 4] {
            word(&mut bytes, value);
        }
    }
    for face in faces {
        for &value in face {
            word(&mut bytes, value);
        }
    }
    bytes
}

fn preview_descriptor(version: u32) -> Vec<u8> {
    let mut strings = Vec::new();
    let terrain = string(&mut strings, "terrain.ter");
    let object = string(&mut strings, "object.mod");
    let placement = string(&mut strings, "instance");
    let mut bytes = b"EQGZ".to_vec();
    for value in [version, strings.len() as u32, 2, version, 0, 0] {
        word(&mut bytes, value);
    }
    bytes.extend(strings);
    for value in [terrain, object] {
        word(&mut bytes, value);
    }
    for model in [u32::MAX, 1].into_iter().skip(usize::from(version == 1)) {
        word(&mut bytes, model);
        word(&mut bytes, placement);
        for component in [0.0f32, 2., 3., 0., 0., 0., 1.] {
            word(&mut bytes, component.to_bits());
        }
        if version == 2 {
            word(&mut bytes, POSITIONS.len() as u32);
            for value in 0..POSITIONS.len() {
                word(&mut bytes, 0xaabb_1100 | value as u32);
            }
        }
    }
    bytes
}

fn fixture(version: u32, faces: &[[u32; 5]], unknown: bool) -> Fixture {
    fixture_with_normal(version, faces, unknown, 1.)
}

fn fixture_with_normal(version: u32, faces: &[[u32; 5]], unknown: bool, normal_z: f32) -> Fixture {
    let f = Fixture::members(vec![
        ("terrain.ter".into(), mesh(true, faces, unknown, normal_z)),
        ("object.mod".into(), mesh(false, &OBJECT_FACES, false, 1.)),
        ("Asymmetric.PNG".into(), png()),
    ]);
    std::fs::write(&f.descriptor, preview_descriptor(version)).unwrap();
    f
}

#[test]
fn exact_zero_area_faces_are_reported_and_omitted_from_both_preview_paths() {
    for version in [1, 2] {
        let f = fixture_with_normal(version, &TERRAIN_FACES, false, 0.999);
        let loaded = f.load().unwrap();
        assert_eq!(loaded.source.version, version);
        for (mesh, expected) in loaded
            .source
            .meshes
            .iter()
            .zip([TERRAIN_FACES.as_slice(), OBJECT_FACES.as_slice()])
        {
            assert_eq!(mesh.vertices.len(), POSITIONS.len());
            assert_eq!(mesh.triangles.len(), expected.len());
            for (triangle, row) in mesh.triangles.iter().zip(expected) {
                assert_eq!(&triangle.vertex_indices, &row[..3]);
                assert_eq!((triangle.material_index, triangle.flags), (row[3], row[4]));
            }
        }
        let geometry = serde_json::to_value(&loaded.report.geometry).unwrap();
        assert_eq!(geometry["meshes"][0]["sentinel_triangles"], 1);
        assert_eq!(geometry["meshes"][1]["sentinel_triangles"], 1);
        assert_eq!(geometry["meshes"][0]["normalized_normals"], POSITIONS.len());
        assert!(geometry["meshes"][1]["normalized_normals"].is_null());
        assert_eq!(loaded.source.meshes[0].vertices[0].normal, [0., 0., 0.999]);
        assert_eq!(loaded.scene.meshes[0].normals[0], [0., 0., 1.]);
        assert_eq!(
            geometry["meshes"][0]["excluded_exact_zero_area_faces"],
            serde_json::json!({
                "material_coincident": 1, "material_axis_collinear": 1, "sentinel_coincident": 1, "sentinel_axis_collinear": 0,
            })
        );
        assert_eq!(
            geometry["meshes"][1]["excluded_exact_zero_area_faces"],
            serde_json::json!({
                "material_coincident": 1, "material_axis_collinear": 0, "sentinel_coincident": 0, "sentinel_axis_collinear": 1,
            })
        );

        let path = f._tmp.path().join("nonzero.glb");
        crate::static_scene::write_static_visual_with_surface_profile(
            &loaded.scene,
            &loaded.recommended_material_policy,
            crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
            &"0".repeat(64),
            &path,
        )
        .unwrap();
        let bytes = std::fs::read(path).unwrap();
        let glb = gltf::Gltf::from_slice(&bytes).unwrap();
        assert_eq!(glb.meshes().len(), 2);
        let expected = [&[0, 2, 1, 0, 5, 1][..], &[1, 5, 2][..]];
        for (mesh, indices) in glb.meshes().zip(expected) {
            assert_eq!(mesh.primitives().len(), 1);
            let primitive = mesh.primitives().next().unwrap();
            let reader = primitive.reader(|_| glb.blob.as_deref());
            assert_eq!(
                reader
                    .read_indices()
                    .unwrap()
                    .into_u32()
                    .collect::<Vec<_>>(),
                indices
            );
            assert_eq!(reader.read_positions().unwrap().len(), POSITIONS.len());
        }
        #[cfg(feature = "editable-visual")]
        crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
    }
}

#[test]
fn a_material_only_on_omitted_faces_has_no_visual_binding_or_texture_lookup() {
    let f = fixture(2, &TERRAIN_FACES, true);
    let inspected = inventory(&f);
    assert_eq!(inspected.required_materials, 2);
    assert_eq!(inspected.unsupported_required_materials, 0);
    assert_eq!(inspected.materials.len(), 4);
    let loaded = f.load().unwrap();
    assert_eq!(loaded.scene.materials.len(), 2);
    assert_eq!(loaded.scene.textures.len(), 1);
    let row = &loaded.report.materials[1];
    assert_eq!(row.shader, "Future.fx");
    assert!(!row.used);
    assert!(row.output_material_index.is_none());
    assert!(row.properties[0].resource_index.is_none());
}

#[test]
fn nonaxis_collinearity_is_omitted_and_malformed_references_still_fail() {
    let collinear = fixture(2, &[TERRAIN_FACES[0], [0, 6, 7, 0, 0]], false);
    let preview = collinear.load().unwrap();
    assert_eq!(preview.report.geometry.meshes[0].output_indices, 3);
    assert_eq!(
        preview.report.geometry.meshes[0]
            .repair
            .as_ref()
            .unwrap()
            .zero_area_faces_omitted,
        1
    );
    assert!(preview.report.geometry.meshes[0]
        .excluded_exact_zero_area_faces
        .is_none());

    for (invalid, reason) in [
        (
            [0, 3, 2, 2, 0],
            "triangle material table ordinal out of range",
        ),
        ([0, 3, 8, 0, 0], "outside vertex count"),
    ] {
        let f = fixture(2, &[TERRAIN_FACES[0], invalid], false);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(reason), "{error}");
    }
    let empty = fixture(2, &[[0, 3, 2, 0, 0]], false);
    let error = format!("{:#}", empty.load().unwrap_err());
    assert!(error.contains("has no visual primitives"), "{error}");
}

#[test]
fn strict_public_bridge_still_refuses_exact_zero_area_faces() {
    for version in [1, 2] {
        let f = fixture(version, &TERRAIN_FACES, false);
        let source = load_binary_zone(&f.archive, DescriptorSource::Loose(&f.descriptor)).unwrap();
        let error = if version == 1 {
            crate::eqg::static_scene::build_static_scene(
                &source,
                Default::default(),
                &Default::default(),
            )
            .unwrap_err()
        } else {
            crate::eqg::static_scene::build_static_scene_with_unapplied_v2_lighting(
                &source,
                Default::default(),
                &Default::default(),
                &Default::default(),
            )
            .unwrap_err()
        };
        assert!(format!("{error:#}").contains("degenerate triangle"));
    }
}
