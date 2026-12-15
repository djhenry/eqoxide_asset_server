use super::*;

const SHADER: &str = "Chroma_MPLBasicAT.fx";
const ALPHA_SHADER: &str = "Alpha_MPLBasicA.fx";
const PROPERTIES: &[(&str, u32)] = &[("e_TextureDiffuse0", 2)];
const RAW_COLORS: [u32; 3] = [0x00a1b2c3, 0x60718293, 0xff123456];

fn model_with_shared_primitives(shader: &str) -> Vec<u8> {
    let mut bytes = model(shader, PROPERTIES, false);
    let header_size = 28;
    let string_bytes = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let material_start = header_size + string_bytes as usize;
    let second_shader = b"Opaque_MPLBasic.fx\0";
    bytes.splice(
        material_start..material_start,
        second_shader.iter().copied(),
    );
    bytes[8..12].copy_from_slice(&(string_bytes + second_shader.len() as u32).to_le_bytes());
    bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
    let material_start = material_start + second_shader.len();
    let mut row = bytes[material_start..material_start + 28].to_vec();
    row[8..12].copy_from_slice(&string_bytes.to_le_bytes());
    bytes.splice(material_start + 28..material_start + 28, row);
    let vertices = bytes.len() - 2 * 20 - 3 * 44;
    for (i, raw) in RAW_COLORS.into_iter().enumerate() {
        let offset = vertices + i * 44 + 24;
        bytes[offset..offset + 4].copy_from_slice(&raw.to_le_bytes());
    }
    let second_material = bytes.len() - 8;
    bytes[second_material..second_material + 4].copy_from_slice(&1u32.to_le_bytes());
    bytes
}

fn fixture(object: Vec<u8>) -> Fixture {
    Fixture::members(vec![
        (
            "terrain.ter".into(),
            model("Opaque_MPLBasic.fx", PROPERTIES, true),
        ),
        ("object.mod".into(), object),
        ("Asymmetric.PNG".into(), png()),
    ])
}

#[test]
fn mplbasicat_mask_uses_mesh_alpha_in_both_descriptor_versions() {
    assert_mesh_alpha(
        SHADER,
        "MASK",
        gltf::material::AlphaMode::Mask,
        Some(96. / 255.),
    );
}

#[test]
fn alpha_mplbasic_blend_uses_mesh_alpha_in_both_descriptor_versions() {
    assert_mesh_alpha(
        ALPHA_SHADER,
        "BLEND",
        gltf::material::AlphaMode::Blend,
        None,
    );
}

fn assert_mesh_alpha(
    shader: &str,
    coverage: &str,
    alpha_mode: gltf::material::AlphaMode,
    cutoff: Option<f32>,
) {
    let f = fixture(model_with_shared_primitives(shader));
    let expected = RAW_COLORS.map(|raw| [1., 1., 1., (raw >> 24) as f32 / 255.]);
    for version in [1, 2] {
        if version == 1 {
            std::fs::write(&f.descriptor, sole_object_descriptor(1)).unwrap();
        } else {
            std::fs::write(&f.descriptor, descriptor()).unwrap();
        }
        let source_inventory = inventory(&f);
        assert_eq!(source_inventory.required_materials, 3);
        assert_eq!(source_inventory.unsupported_required_materials, 0);
        assert_eq!(source_inventory.readiness, "not-evaluated");
        let r = f.load().unwrap();
        assert!(r
            .report
            .limitations
            .iter()
            .any(|entry| entry
                .starts_with("Selected materials use packed mesh alpha through COLOR_0")));
        let object = &r.scene.meshes[1];
        assert_eq!(
            object.primitives[0].colors.as_deref(),
            Some(expected.as_slice())
        );
        assert!(object.primitives[1].colors.is_none());
        assert_eq!(
            r.source.meshes[1]
                .vertices
                .iter()
                .map(|v| v.color.unwrap())
                .collect::<Vec<_>>(),
            RAW_COLORS
        );
        if version == 2 {
            assert_eq!(
                r.source.placements[1].extension_words().collect::<Vec<_>>(),
                [0xdeadbeef, 1, 0xff001122]
            );
            assert!(!r.report.lighting.is_empty());
        }
        let row = &r.report.materials[1];
        assert_eq!(row.coverage, coverage);
        assert_eq!(row.cutoff, cutoff);
        assert_eq!(row.base_color_factor, Some([1.; 4]));
        assert_eq!(row.double_sided, Some(false));
        assert!(row.decisions.iter().any(|d| d.contains("COLOR_0")));

        let output = f._tmp.path().join("profile.glb");
        let requirements = crate::static_scene::write_static_visual_with_surface_profile(
            &r.scene,
            &r.recommended_material_policy,
            crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
            &"0".repeat(64),
            &output,
        )
        .unwrap()
        .requirements;
        assert!(requirements
            .capabilities
            .iter()
            .any(|c| c == "vertex-rgba-v1"));
        let bytes = std::fs::read(output).unwrap();
        let gltf = gltf::Gltf::from_slice(&bytes).unwrap();
        let mesh = gltf.meshes().nth(1).unwrap();
        let mut primitives = mesh.primitives();
        let alpha_primitive = primitives.next().unwrap();
        assert_eq!(alpha_primitive.material().alpha_mode(), alpha_mode);
        assert_eq!(alpha_primitive.material().alpha_cutoff(), cutoff);
        assert!(!alpha_primitive.material().double_sided());
        assert_eq!(
            alpha_primitive
                .material()
                .pbr_metallic_roughness()
                .base_color_texture()
                .unwrap()
                .tex_coord(),
            0
        );
        let colors: Vec<_> = alpha_primitive
            .reader(|_| gltf.blob.as_deref())
            .read_colors(0)
            .unwrap()
            .into_rgba_f32()
            .collect();
        assert_eq!(colors, expected);
        let opaque = primitives.next().unwrap();
        assert!(opaque.get(&gltf::Semantic::Colors(0)).is_none());
        assert_eq!(
            opaque.material().alpha_mode(),
            gltf::material::AlphaMode::Opaque
        );
        #[cfg(feature = "editable-visual")]
        crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
    }
}

#[test]
fn mplbasicat_charges_one_full_pool_of_rgba_in_the_bridge_budget() {
    assert_mesh_alpha_budget(SHADER);
}

#[test]
fn alpha_mplbasic_charges_one_full_pool_of_rgba_in_the_bridge_budget() {
    assert_mesh_alpha_budget(ALPHA_SHADER);
}

fn assert_mesh_alpha_budget(shader: &str) {
    let control = fixture(model_with_shared_primitives("Opaque_MPLBasic.fx"));
    let with_alpha = fixture(model_with_shared_primitives(shader));
    let load = |fixture: &Fixture, max_output_bytes| {
        let mut limits = EqgPbrLimits::default();
        limits.bridge.max_output_bytes = max_output_bytes;
        load_eqg_pbr_preview(
            &fixture.archive,
            DescriptorSource::Loose(&fixture.descriptor),
            &limits,
        )
    };
    let (mut lower, mut upper) = (0, 4096);
    while lower < upper {
        let middle = (lower + upper) / 2;
        if load(&control, middle).is_ok() {
            upper = middle;
        } else {
            lower = middle + 1;
        }
    }
    load(&control, lower).unwrap();
    let exact_limit = lower + 3 * 16;
    load(&with_alpha, exact_limit).unwrap();
    let error = load(&with_alpha, exact_limit - 1).unwrap_err();
    assert!(error.to_string().contains("output payload budget exceeded"));
}

#[test]
fn mplbasicat_refuses_older_mesh_layout_without_vertex_alpha() {
    assert_requires_packed_alpha(SHADER);
}

#[test]
fn alpha_mplbasic_refuses_older_mesh_layout_without_vertex_alpha() {
    assert_requires_packed_alpha(ALPHA_SHADER);
}

fn assert_requires_packed_alpha(shader: &str) {
    let mut bytes = model(shader, PROPERTIES, false);
    let vertices = bytes.len() - 2 * 20 - 3 * 44;
    let triangles = bytes.split_off(vertices + 3 * 44);
    let source = bytes.split_off(vertices);
    bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
    for row in source.chunks_exact(44) {
        bytes.extend_from_slice(&row[..24]);
        bytes.extend_from_slice(&row[28..36]);
    }
    bytes.extend(triangles);
    let f = fixture(bytes);
    let error = f.load().unwrap_err();
    assert!(
        error
            .to_string()
            .contains("requires mesh v3 packed vertex alpha"),
        "{error:#}"
    );
}
