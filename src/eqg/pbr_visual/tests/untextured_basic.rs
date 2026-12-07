use super::*;

const SHADER: &str = "Opaque_MPLBasic.fx";
const DIFFUSE: &[(&str, u32)] = &[("e_TextureDiffuse0", 2)];

fn fixture(terrain: &[(&str, u32)], object: &[(&str, u32)], diffuse: Option<Vec<u8>>) -> Fixture {
    let mut members = vec![
        ("terrain.ter".into(), model(SHADER, terrain, true)),
        ("object.mod".into(), model(SHADER, object, false)),
    ];
    if let Some(bytes) = diffuse {
        members.push(("Asymmetric.PNG".into(), bytes));
    }
    Fixture::members(members)
}

#[test]
fn empty_basic_uses_a_standard_material_without_a_texture() {
    for textured in [false, true] {
        let f = if textured {
            fixture(&[], DIFFUSE, Some(png()))
        } else {
            fixture(&[], &[], None)
        };
        for version in [1, 2] {
            let desc = if version == 1 {
                sole_object_descriptor(1)
            } else {
                descriptor()
            };
            std::fs::write(&f.descriptor, desc).unwrap();
            let preview = f.load().unwrap();
            let inventory = inventory(&f);
            assert_eq!(inventory.required_materials, 2);
            assert_eq!(inventory.unsupported_required_materials, 0);
            assert_eq!(inventory.readiness, "not-evaluated");
            assert!(inventory.materials[0].properties.is_empty());
            assert_eq!(preview.source.version, version);
            assert!(preview.source.meshes[0].materials[0].properties.is_empty());
            assert_eq!(preview.preserved_resources.len(), usize::from(textured));
            assert_eq!(preview.scene.textures.len(), usize::from(textured));
            assert_eq!(preview.report.materials[0].output_material_index, Some(0));
            assert_eq!(preview.report.materials[0].output_texture_index, None);
            assert_eq!(preview.report.materials[0].coverage, "OPAQUE");
            assert!(preview.report.materials[0]
                .decisions
                .iter()
                .any(|entry| entry.contains("untextured")));
            assert_eq!(
                preview.report.materials[1].output_texture_index,
                textured.then_some(0)
            );

            let path = f._tmp.path().join("basic.glb");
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
            assert_eq!(glb.images().len(), usize::from(textured));
            assert_eq!(glb.textures().len(), usize::from(textured));
            assert_eq!(glb.materials().len(), 2);
            for (index, material) in glb.materials().enumerate() {
                assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Opaque);
                assert!(!material.double_sided());
                let pbr = material.pbr_metallic_roughness();
                assert_eq!(pbr.base_color_factor(), [1.; 4]);
                assert_eq!(pbr.metallic_factor(), 0.);
                assert_eq!(pbr.roughness_factor(), 1.);
                assert_eq!(
                    pbr.base_color_texture().map(|info| info.texture().index()),
                    (index == 1 && textured).then_some(0)
                );
            }
            for (index, mesh) in glb.meshes().enumerate() {
                let primitive = mesh.primitives().next().unwrap();
                assert_eq!(primitive.material().index(), Some(index));
                let reader = primitive.reader(|_| glb.blob.as_deref());
                assert_eq!(
                    reader
                        .read_indices()
                        .unwrap()
                        .into_u32()
                        .collect::<Vec<_>>(),
                    [0, 2, 1]
                );
                assert_eq!(reader.read_positions().unwrap().len(), 3);
            }
            #[cfg(feature = "editable-visual")]
            crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
        }
    }
}

#[test]
fn basic_never_turns_malformed_or_missing_diffuse_into_an_untextured_material() {
    for (properties, bytes, expected) in [
        (
            &[("e_TextureDiffuse0", 0)][..],
            Some(png()),
            "wrong-kind material property",
        ),
        (
            &[("e_TextureNormal0", 2)][..],
            Some(png()),
            "wrong-kind material property",
        ),
        (
            DIFFUSE,
            Some(b"broken PNG".to_vec()),
            "validate required image",
        ),
        (DIFFUSE, None, "Asymmetric.PNG"),
    ] {
        let f = fixture(properties, DIFFUSE, bytes);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn empty_property_sets_for_other_shaders_remain_unsupported() {
    let f = Fixture::new("Opaque_MaxC1.fx", &[]);
    assert_eq!(inventory(&f).unsupported_required_materials, 2);
    let error = format!("{:#}", f.load().unwrap_err());
    assert!(error.contains("cardinality mismatch"), "{error}");
}
