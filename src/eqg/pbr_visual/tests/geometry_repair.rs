use super::*;

fn terrain_source(missing: [f32; 3], opposite: bool) -> Vec<u8> {
    let mut terrain = model("Chroma_MPLBasicAT.fx", &[("e_TextureDiffuse0", 2)], true);
    let attributes = terrain.len() - 2 * 20 - 3 * 44;
    for (i, value) in missing.into_iter().enumerate() {
        let from = attributes + 12 + 4 * i;
        terrain[from..from + 4].copy_from_slice(&value.to_le_bytes());
    }
    if opposite {
        let retained_normal_z = attributes + 44 + 20;
        terrain[retained_normal_z..retained_normal_z + 4].copy_from_slice(&0.999_f32.to_le_bytes());
    }
    let added = if opposite { 2u32 } else { 1 };
    terrain[20..24].copy_from_slice(&(2 + added).to_le_bytes());
    if opposite {
        for n in [0, 2, 1, 0, 3] {
            word(&mut terrain, n);
        }
    }
    for n in [0, 1, 1, 0, 3] {
        word(&mut terrain, n);
    }
    terrain
}

fn fixture(missing: [f32; 3], opposite: bool) -> Fixture {
    with_terrain(terrain_source(missing, opposite))
}

fn with_terrain(terrain: Vec<u8>) -> Fixture {
    Fixture::members(vec![
        ("terrain.ter".into(), terrain),
        (
            "object.mod".into(),
            model("Opaque_MaxC1.fx", &[("e_TextureDiffuse0", 2)], false),
        ),
        ("Asymmetric.PNG".into(), png()),
    ])
}

#[test]
fn repairs_only_missing_render_normals_in_face_winding_and_copies_vertex_alpha() {
    for version in [1, 2] {
        let f = fixture([0., -0., 0.], true);
        if version == 1 {
            std::fs::write(&f.descriptor, sole_object_descriptor(1)).unwrap();
        }
        let preview = f.load().unwrap();
        assert_eq!(preview.report.geometry.output_indices, 9);
        let terrain = &preview.scene.meshes[0];
        assert_eq!(terrain.positions.len(), 4);
        assert_eq!(preview.source.meshes[0].vertices.len(), 3);
        assert_eq!(
            preview.source.meshes[0].vertices[0]
                .normal
                .map(f32::to_bits),
            [0, 0x80000000, 0]
        );
        assert_eq!(preview.source.meshes[0].triangles.len(), 4);
        let p = &terrain.primitives[0];
        assert_eq!(p.indices.len(), 6);
        assert_eq!(terrain.normals[p.indices[0] as usize], [0., 0., 1.]);
        assert_eq!(terrain.normals[p.indices[3] as usize], [0., 0., -1.]);
        assert_ne!(p.indices[0], p.indices[3]);
        assert_eq!(
            terrain.positions[p.indices[0] as usize],
            terrain.positions[p.indices[3] as usize]
        );
        assert_eq!(
            terrain.uvs[p.indices[0] as usize],
            terrain.uvs[p.indices[3] as usize]
        );
        assert_eq!(terrain.normals[p.indices[1] as usize], [0., 0., 1.]);
        assert_eq!(p.colors.as_ref().unwrap().len(), terrain.positions.len());
        for corner in [p.indices[0], p.indices[3]] {
            assert_eq!(
                p.colors.as_ref().unwrap()[corner as usize],
                [1., 1., 1., 1. / 255.]
            );
        }
        let row = serde_json::to_value(&preview.report.geometry.meshes[0]).unwrap();
        assert_eq!(row["repair"]["zero_area_faces_omitted"], 1);
        assert_eq!(row["repair"]["missing_source_normals"], 1);
        assert_eq!(row["repair"]["generated_normal_corners"], 2);
        assert_eq!(row["normalized_normals"], 1);
        assert_eq!(
            row["excluded_exact_zero_area_faces"]["material_coincident"],
            1
        );
        assert_eq!(preview.source.meshes[0].vertices[1].normal, [0., 0., 0.999]);
        let out = f._tmp.path().join("repaired.glb");
        crate::static_scene::write_static_visual_with_surface_profile(
            &preview.scene,
            &preview.recommended_material_policy,
            crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
            &"0".repeat(64),
            &out,
        )
        .unwrap();
        #[cfg(feature = "editable-visual")]
        eqoxide_assets::decode_static_visual(&std::fs::read(out).unwrap(), &Default::default())
            .unwrap();
    }
}

#[test]
fn geometry_repair_preserves_nonzero_and_finite_normal_validation() {
    for (normal, message) in [
        ([2., 0., 0.], "length between 0.99 and 1.01"),
        (
            [f32::INFINITY, 0., 0.],
            "non-finite position, normal, or primary UV",
        ),
    ] {
        let f = fixture(normal, false);
        assert!(format!("{:#}", f.load().unwrap_err()).contains(message));
    }
}

#[test]
fn preview_preflight_charges_expanded_geometry_and_instance_work() {
    let f = fixture([0.; 3], true);
    let preview = f.load().unwrap();
    let mut limits = EqgPbrLimits::default();
    limits.bridge.max_transform_visits = preview.report.geometry.transform_visits - 1;
    let problem = load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), &limits)
        .unwrap_err();
    assert!(format!("{problem:#}").contains("transform visit budget"));
    limits.bridge.max_transform_visits = preview.report.geometry.transform_visits;
    load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), &limits).unwrap();
}

#[test]
fn omits_a_material_used_only_by_a_zero_area_face() {
    let mut terrain = terrain_source([0., 0., 1.], false);
    let header = 24;
    let old_len = u32::from_le_bytes(terrain[8..12].try_into().unwrap());
    let shader = b"Unused_ZeroArea_Only.fx\0";
    let material = terrain.len() - 3 * 20 - 3 * 44;
    let mut row = Vec::new();
    for value in [99, 0, old_len, 0] {
        word(&mut row, value);
    }
    terrain.splice(material..material, row);
    let strings_end = header + old_len as usize;
    terrain.splice(strings_end..strings_end, shader.iter().copied());
    terrain[8..12].copy_from_slice(&(old_len + shader.len() as u32).to_le_bytes());
    terrain[12..16].copy_from_slice(&2u32.to_le_bytes());
    let last_material = terrain.len() - 8;
    terrain[last_material..last_material + 4].copy_from_slice(&1u32.to_le_bytes());
    let f = with_terrain(terrain);
    assert_eq!(inventory(&f).unsupported_required_materials, 0);
    let preview = f.load().unwrap();
    assert_eq!(preview.scene.materials.len(), 2);
    assert_eq!(preview.scene.meshes[0].primitives.len(), 1);
    let source_only = preview
        .report
        .materials
        .iter()
        .find(|row| row.shader == "Unused_ZeroArea_Only.fx")
        .unwrap();
    assert!(!source_only.used);
    assert!(source_only.output_material_index.is_none());
}

#[test]
fn projected_vertex_and_color_payload_limits_charge_the_extra_corner() {
    let repaired = fixture([0.; 3], true);
    let authored = fixture([0., 0., 1.], true);
    let load = |f: &Fixture, limits: &EqgPbrLimits| {
        load_eqg_pbr_preview(&f.archive, DescriptorSource::Loose(&f.descriptor), limits)
    };
    let mut limits = EqgPbrLimits::default();
    limits.bridge.max_vertices = 6;
    assert!(load(&authored, &limits).is_ok());
    assert!(
        format!("{:#}", load(&repaired, &limits).unwrap_err()).contains("projected vertex count")
    );
    limits.bridge.max_vertices = 7;
    assert!(load(&repaired, &limits).is_ok());

    let first_success = |f| {
        let mut limits = EqgPbrLimits::default();
        let mut below = 0;
        let mut above = 4096;
        assert!(load(f, &limits).is_ok());
        while above - below > 1 {
            let probe = (below + above) / 2;
            limits.bridge.max_output_bytes = probe;
            if load(f, &limits).is_ok() {
                above = probe;
            } else {
                below = probe;
            }
        }
        limits.bridge.max_output_bytes = above;
        assert!(load(f, &limits).is_ok());
        above
    };
    assert_eq!(first_success(&repaired) - first_success(&authored), 32 + 16);
}
