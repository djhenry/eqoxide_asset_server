use super::*;

const UNIT: [f32; 3] = [-0.0, 0.0, 1.0];
const SHORT: [f32; 3] = [0.5946, 0.7928, -0.0];
const LONG: [f32; 3] = [-0.6054, 0.0, 0.8072];

fn mesh(terrain: bool, normals: [[f32; 3]; 3]) -> Vec<u8> {
    let mut bytes = model("Opaque_MPLBasic.fx", &[("e_TextureDiffuse0", 2)], terrain);
    const TRIANGLES: usize = 2 * 20;
    const VERTEX_BYTES: usize = 44;
    let vertex_start = bytes.len() - TRIANGLES - 3 * VERTEX_BYTES;
    for (index, normal) in normals.into_iter().enumerate() {
        let normal_start = vertex_start + index * VERTEX_BYTES + 12;
        for (offset, component) in normal.into_iter().enumerate() {
            let at = normal_start + 4 * offset;
            bytes[at..at + 4].copy_from_slice(&component.to_le_bytes());
        }
    }
    bytes
}

fn fixture(version: u32, terrain: [[f32; 3]; 3], object: [[f32; 3]; 3]) -> Fixture {
    let f = Fixture::members(vec![
        ("terrain.ter".into(), mesh(true, terrain)),
        ("object.mod".into(), mesh(false, object)),
        ("Asymmetric.PNG".into(), png()),
    ]);
    let desc = if version == 1 {
        sole_object_descriptor(1)
    } else {
        descriptor()
    };
    std::fs::write(&f.descriptor, desc).unwrap();
    f
}

fn verify_vector(actual: [f32; 3], direction: [f32; 3]) {
    let length_squared: f32 = actual
        .into_iter()
        .map(|component| component * component)
        .sum();
    assert!((length_squared - 1.0).abs() < 2e-7, "normal {actual:?}");
    for (projected, reference) in actual.into_iter().zip(direction) {
        assert!((projected - reference).abs() < 2e-7);
    }
}

#[test]
fn near_unit_normals_are_normalized_only_in_emitted_visual_data() {
    let source_normals = [[SHORT, UNIT, UNIT], [UNIT, LONG, UNIT]];
    for version in [1, 2] {
        let f = fixture(version, source_normals[0], source_normals[1]);
        let preview = f.load().unwrap();
        assert_eq!(preview.source.version, version);
        for (source, normals) in preview.source.meshes.iter().zip(source_normals) {
            for (vertex, normal) in source.vertices.iter().zip(normals) {
                assert_eq!(vertex.normal.map(f32::to_bits), normal.map(f32::to_bits));
            }
        }
        assert_eq!(preview.scene.meshes.len(), 2);
        verify_vector(preview.scene.meshes[0].normals[0], [0.8, 0.6, -0.0]);
        verify_vector(preview.scene.meshes[1].normals[1], [0.0, -0.6, 0.8]);
        for (index, mesh) in preview.scene.meshes.iter().enumerate() {
            assert_eq!(
                mesh.normals[1 - index].map(f32::to_bits),
                [0.0f32, -0.0, 1.0].map(f32::to_bits)
            );
            assert_eq!(mesh.primitives[0].indices, [0, 2, 1]);
        }
        let report = serde_json::to_value(&preview.report.geometry).unwrap();
        assert_eq!(report["meshes"][0]["normalized_normals"], 1);
        assert_eq!(report["meshes"][1]["normalized_normals"], 1);

        let path = f._tmp.path().join("normals.glb");
        crate::static_scene::write_static_visual_with_surface_profile(
            &preview.scene,
            &preview.recommended_material_policy,
            crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
            &"0".repeat(64),
            &path,
        )
        .unwrap();
        let bytes = std::fs::read(path).unwrap();
        let glb = gltf::Gltf::from_slice(&bytes).unwrap();
        let expected = [[0.8, -0.0, -0.6], [0.0, 0.8, 0.6]];
        for (index, mesh) in glb.meshes().enumerate() {
            let primitive = mesh.primitives().next().unwrap();
            let reader = primitive.reader(|_| glb.blob.as_deref());
            verify_vector(
                reader.read_normals().unwrap().nth(index).unwrap(),
                expected[index],
            );
        }
        #[cfg(feature = "editable-visual")]
        crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
    }
}

#[test]
fn preview_refuses_unrepairable_normals_and_omits_zero_repair_counts() {
    for invalid in [
        [0.0, 0.0, 0.989],
        [0.0, 0.0, 1.011],
        [f32::MAX, 0.0, 0.0],
        [f32::INFINITY, 0.0, 0.0],
        [f32::NAN, 0.0, 0.0],
    ] {
        let error = fixture(2, [UNIT, invalid, UNIT], [UNIT; 3])
            .load()
            .unwrap_err();
        let diagnostic = format!("{error:#}");
        assert!(
            diagnostic.contains("normal") || diagnostic.contains("nonfinite"),
            "{diagnostic}"
        );
    }
    let control = fixture(2, [[1.00001, -0.0, 0.0], UNIT, UNIT], [UNIT; 3])
        .load()
        .unwrap();
    assert_eq!(
        control.scene.meshes[0].normals[0].map(f32::to_bits),
        [-0.0f32, 1.00001, 0.0].map(f32::to_bits)
    );
    let report = serde_json::to_value(&control.report.geometry).unwrap();
    assert!(report["meshes"][0].get("normalized_normals").is_none());
    assert!(report["meshes"][1].get("normalized_normals").is_none());
}

#[test]
fn public_bridges_still_refuse_near_unit_and_missing_source_normals() {
    for version in [1, 2] {
        for invalid in [SHORT, [0.0; 3]] {
            let f = fixture(version, [invalid, UNIT, UNIT], [UNIT; 3]);
            let source =
                load_binary_zone(&f.archive, DescriptorSource::Loose(&f.descriptor)).unwrap();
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
            assert!(format!("{error:#}").contains("source normals must be unit length"));
        }
    }
}
