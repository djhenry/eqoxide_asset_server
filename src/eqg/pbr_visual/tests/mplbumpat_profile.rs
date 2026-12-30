use super::*;

const SHADER: &str = "Chroma_MPLBumpAT.fx";
const DIFFUSE: &str = "e_TextureDiffuse0";
const NORMAL: &str = "e_TextureNormal0";
const COVERAGE: &str = "e_TextureCoverage0";
const FALLBACK: &str = "e_TextureFallback0";
const SCALE: &str = "e_fCoverageScale0";
const SHININESS: &str = "e_fShininess0";
const PROPERTIES: &[(&str, u32)] = &[
    (DIFFUSE, 2),
    (NORMAL, 2),
    (COVERAGE, 2),
    (FALLBACK, 2),
    (SCALE, 0),
];
const RAW: [u32; 4] = [0x60123456, 0xfd987654, 0xff010203, 0x5fa1b2c3];

fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn coverage_dds() -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[..4].copy_from_slice(b"DDS ");
    for (offset, value) in [
        (4, 124),
        (8, 0x81007),
        (12, 4),
        (16, 8),
        (20, 32),
        (76, 32),
        (80, 4),
        (84, u32::from_le_bytes(*b"DXT5")),
        (108, 0x1000),
    ] {
        put(&mut bytes, offset, value);
    }
    // Two palettes with entirely different codes for alpha 255.
    bytes.extend([255, 41, 0, 0, 0, 0, 0, 0, 0x1f, 0, 0, 0xf8, 0, 0, 0, 0]);
    bytes.extend([
        26, 79, 255, 255, 255, 255, 255, 255, 0xe0, 7, 0, 0, 0, 0, 0, 0,
    ]);
    bytes
}

fn object(
    shader: &str,
    props: &[(&str, u32)],
    scale: f32,
    diffuse: &'static str,
    fallback: &'static str,
) -> Vec<u8> {
    let mut bytes = model_with_images(shader, props, false, |prop| match prop {
        COVERAGE => "coverage.dds",
        NORMAL => "None",
        FALLBACK => fallback,
        _ => diffuse,
    });
    let len = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let shader_name = b"Opaque_MPLBasic.fx\0";
    let start = 28 + len as usize;
    bytes.splice(start..start, shader_name.iter().copied());
    put(&mut bytes, 8, len + shader_name.len() as u32);
    put(&mut bytes, 12, 2);
    put(&mut bytes, 16, 4);
    let start = start + shader_name.len();
    for (index, &(name, kind)) in props.iter().enumerate() {
        let value = match (name, kind) {
            (SCALE, 0) => scale,
            (SHININESS, 0) => 12.0,
            _ => continue,
        };
        put(&mut bytes, start + 16 + index * 12 + 8, value.to_bits());
    }
    let mut neighbor = bytes[start..start + 16].to_vec();
    put(&mut neighbor, 8, len);
    put(&mut neighbor, 12, 1);
    neighbor.extend_from_slice(&bytes[start + 16..start + 28]);
    let end = start + 16 + props.len() * 12;
    bytes.splice(end..end, neighbor);
    let mut last_vertex = bytes[end + 28 + 2 * 44..end + 28 + 3 * 44].to_vec();
    put(&mut last_vertex, 0, 1f32.to_bits());
    let triangles = bytes.len() - 2 * 20;
    bytes.splice(triangles..triangles, last_vertex);
    let end = bytes.len();
    let vertices = end - 2 * 20 - 4 * 44;
    for (index, raw) in RAW.into_iter().enumerate() {
        put(&mut bytes, vertices + index * 44 + 24, raw);
    }
    for (i, value) in [1, 2, 3, 1, 0].into_iter().enumerate() {
        put(&mut bytes, end - 20 + i * 4, value);
    }
    bytes
}

fn fixture(object: Vec<u8>, coverage: Vec<u8>, fallback: Option<Vec<u8>>) -> Fixture {
    let mut members = vec![
        (
            "terrain.ter".into(),
            model("Opaque_MPLBasic.fx", &[(DIFFUSE, 2)], true),
        ),
        ("object.mod".into(), object),
        ("Asymmetric.PNG".into(), png()),
        ("coverage.dds".into(), coverage),
    ];
    if let Some(bytes) = fallback {
        members.push(("fallback.png".into(), bytes));
    }
    let f = Fixture::members(members);
    std::fs::write(&f.descriptor, sole_object_descriptor(1)).unwrap();
    f
}

fn regular_object() -> Vec<u8> {
    object(SHADER, PROPERTIES, 0.05, "Asymmetric.PNG", "coverage.dds")
}

fn with_v2_descriptor(f: &Fixture) {
    let mut source = descriptor();
    let string_bytes = u32::from_le_bytes(source[8..12].try_into().unwrap());
    let mut at = 28 + string_bytes as usize + 4 * 4;
    for placement in 0..5 {
        assert_eq!(&source[at + 36..at + 40], &3u32.to_le_bytes());
        if matches!(placement, 1 | 2) {
            put(&mut source, at + 36, 4);
            source.splice(at + 52..at + 52, 0x12345678u32.to_le_bytes());
            at += 4;
        }
        at += 52;
    }
    std::fs::write(&f.descriptor, source).unwrap();
}

#[test]
fn bump_mask_preserves_used_vertex_alpha_and_distinct_roles_in_v1_and_v2() {
    let coverage = coverage_dds();
    let f = fixture(regular_object(), coverage.clone(), None);
    for version in [1, 2] {
        if version == 2 {
            with_v2_descriptor(&f);
        }
        let r = f.load().unwrap();
        assert_eq!(r.source.version, version);
        assert_eq!(
            r.source.meshes[1]
                .vertices
                .iter()
                .map(|v| v.color.unwrap())
                .collect::<Vec<_>>(),
            RAW
        );
        let expected = RAW.map(|raw| [1., 1., 1., (raw >> 24) as f32 / 255.]);
        assert_eq!(
            r.scene.meshes[1].primitives[0].colors.as_deref(),
            Some(expected.as_slice())
        );
        assert!(r.scene.meshes[1].primitives[1].colors.is_none());
        let row = &r.report.materials[1];
        assert_eq!(row.cutoff, Some(48. / 255.));
        assert_eq!(row.double_sided, Some(false));
        assert_eq!(row.coverage, "MASK");
        let props = &row.properties;
        assert_eq!(props[4].value_word, 0.05f32.to_bits());
        assert_eq!(props[2].resource_index, props[3].resource_index);
        assert!(props[1].resource_index.is_none());
        let idx = props[2].resource_index.unwrap();
        assert_eq!(r.preserved_resources[idx].bytes, coverage);
        assert_eq!(
            r.preserved_resources[idx]
                .uses
                .iter()
                .map(|u| format!("{:?}", u.role))
                .collect::<Vec<_>>(),
            ["Coverage", "Fallback"]
        );
        assert_eq!(r.report.resources[idx].output_texture_index, None);
        assert!(row
            .decisions
            .iter()
            .any(|d| d.contains("opaque coverage alpha")));

        let output = f._tmp.path().join("bump.glb");
        crate::static_scene::write_static_visual_with_surface_profile(
            &r.scene,
            &r.recommended_material_policy,
            crate::static_scene::StaticMaterialProfile::ScalarPbrHdrBlendV1,
            &"0".repeat(64),
            &output,
        )
        .unwrap();
        let bytes = std::fs::read(output).unwrap();
        let asset = gltf::Gltf::from_slice(&bytes).unwrap();
        let mesh = asset.meshes().nth(1).unwrap();
        let mut parts = mesh.primitives();
        let masked = parts.next().unwrap();
        assert_eq!(
            masked.material().alpha_mode(),
            gltf::material::AlphaMode::Mask
        );
        assert_eq!(masked.material().alpha_cutoff(), Some(48. / 255.));
        assert_eq!(
            masked
                .material()
                .pbr_metallic_roughness()
                .base_color_texture()
                .unwrap()
                .tex_coord(),
            0
        );
        let colors = masked
            .reader(|_| asset.blob.as_deref())
            .read_colors(0)
            .unwrap()
            .into_rgba_f32()
            .collect::<Vec<_>>();
        assert_eq!(colors, expected);
        assert!(parts
            .next()
            .unwrap()
            .get(&gltf::Semantic::Colors(0))
            .is_none());
        #[cfg(feature = "editable-visual")]
        crate::editable_visual::export_editable_visual(&bytes, &Default::default()).unwrap();
    }
}

#[test]
fn bump_rejects_low_alpha_and_nonfinite_scaled_uv_only_when_used() {
    let mut mesh = regular_object();
    let first_triangle = mesh.len() - 40;
    put(&mut mesh, first_triangle + 8, 3);
    let f = fixture(mesh, coverage_dds(), None);
    assert_eq!(inventory(&f).unsupported_required_materials, 0);
    let error = format!("{:#}", f.load().unwrap_err());
    assert!(error.contains("vertex alpha at least 96"), "{error}");

    let mut mesh = regular_object();
    put(&mut mesh, first_triangle + 8, 4);
    let error = format!(
        "{:#}",
        fixture(mesh, coverage_dds(), None).load().unwrap_err()
    );
    assert!(error.contains("vertex index"), "{error}");

    for scale in [f32::NAN, f32::INFINITY, f32::MAX] {
        let mut mesh = object(SHADER, PROPERTIES, scale, "Asymmetric.PNG", "coverage.dds");
        let second_uv_x = mesh.len() - 40 - 3 * 44 + 28;
        put(&mut mesh, second_uv_x, 2f32.to_bits());
        let error = format!(
            "{:#}",
            fixture(mesh, coverage_dds(), None).load().unwrap_err()
        );
        assert!(error.contains("coverage scale"), "{error}");
    }

    let mut unused = object(
        SHADER,
        PROPERTIES,
        f32::NAN,
        "Asymmetric.PNG",
        "missing.png",
    );
    let unused_triangle = unused.len() - 40;
    put(&mut unused, unused_triangle + 12, u32::MAX);
    let r = fixture(unused, b"unused coverage".to_vec(), None)
        .load()
        .unwrap();
    assert!(!r.report.materials[1].used);
    assert_eq!(r.report.materials[1].coverage, "uninterpreted-unused");
    assert_eq!(
        r.report.materials[1].properties[4].value_word,
        f32::NAN.to_bits()
    );
    assert_eq!(r.preserved_resources.len(), 1);
}

#[test]
fn bump_coverage_scope_rejects_bad_layout_alpha_and_fallback() {
    let coverage = coverage_dds();
    let mut nonopaque = coverage.clone();
    nonopaque[146] &= !7;
    let mut trailing = coverage.clone();
    trailing.push(0);
    let mut malformed = vec![(nonopaque, "opaque coverage alpha"), (trailing, "payload")];
    malformed.push((coverage[..coverage.len() - 1].to_vec(), "payload"));
    for (offset, value) in [
        (16, 7),
        (24, 1),
        (28, 2),
        (84, u32::from_le_bytes(*b"DXT3")),
        (112, 0x200),
        (112, 0x200000),
    ] {
        let mut bytes = coverage.clone();
        put(&mut bytes, offset, value);
        malformed.push((bytes, "coverage"));
    }
    malformed.push((png(), "BC3"));
    for (bytes, reason) in malformed {
        let f = fixture(regular_object(), bytes, None);
        assert_eq!(inventory(&f).unsupported_required_materials, 0);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(reason), "{error}");
    }
    for contents in [None, Some(b"broken fallback".to_vec())] {
        let f = fixture(
            object(SHADER, PROPERTIES, 0.05, "Asymmetric.PNG", "fallback.png"),
            coverage_dds(),
            contents,
        );
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains("fallback.png"), "{error}");
    }
}

#[test]
fn bump_coverage_work_is_precharged_once_even_if_also_diffuse_and_fallback() {
    let f = fixture(
        object(SHADER, PROPERTIES, 0.05, "coverage.dds", "coverage.dds"),
        coverage_dds(),
        None,
    );
    let exact = 4 * 8 + 32 * 9;
    let load = |work| {
        load_eqg_pbr_preview(
            &f.archive,
            DescriptorSource::Loose(&f.descriptor),
            &EqgPbrLimits {
                max_decoded_pixel_bytes: work,
                ..Default::default()
            },
        )
    };
    let r = load(exact).unwrap();
    assert_eq!(r.report.budget.decoded_pixel_bytes, exact);
    let member = &r
        .report
        .resources
        .iter()
        .find(|row| row.exact_name == "coverage.dds")
        .unwrap();
    assert!(member.output_texture_index.is_some());
    let error = format!("{:#}", load(exact - 1).unwrap_err());
    assert!(error.contains("decoded pixel work limit"), "{error}");
    let mut transparent = coverage_dds();
    transparent[146] &= !7;
    let before_scan = fixture(regular_object(), transparent, None);
    let error = load_eqg_pbr_preview(
        &before_scan.archive,
        DescriptorSource::Loose(&before_scan.descriptor),
        &EqgPbrLimits {
            max_decoded_pixel_bytes: exact - 1,
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("decoded pixel work limit"), "{error}");
}

#[test]
fn bump_requires_exact_typed_schema_and_mesh_alpha_layout() {
    for (shader, props, diagnostic) in [
        (
            "Chroma_MPLBumpAT.FX",
            PROPERTIES,
            "unsupported required shader",
        ),
        (SHADER, &PROPERTIES[..4], "cardinality mismatch"),
        (
            SHADER,
            &[
                (DIFFUSE, 2),
                (NORMAL, 2),
                (COVERAGE, 2),
                (FALLBACK, 0),
                (SCALE, 0),
            ][..],
            "wrong-kind",
        ),
    ] {
        let mesh = object(shader, props, 0.05, "Asymmetric.PNG", "coverage.dds");
        let f = fixture(mesh, coverage_dds(), None);
        assert_eq!(inventory(&f).unsupported_required_materials, 1);
        let error = format!("{:#}", f.load().unwrap_err());
        assert!(error.contains(diagnostic), "{error}");
    }
    let mut mesh = regular_object();
    let end = mesh.len() - 40;
    let triangles = mesh.split_off(end);
    let vertices = mesh.split_off(end - 4 * 44);
    put(&mut mesh, 4, 1);
    for row in vertices.chunks_exact(44) {
        mesh.extend_from_slice(&row[..24]);
        mesh.extend_from_slice(&row[28..36]);
    }
    mesh.extend(triangles);
    let error = format!(
        "{:#}",
        fixture(mesh, coverage_dds(), None).load().unwrap_err()
    );
    assert!(
        error.contains("requires mesh v3 packed vertex alpha"),
        "{error}"
    );
}

fn coverage_chain() -> Vec<u8> {
    let mut bytes = coverage_dds();
    for (offset, value) in [(8, 0xa1007), (28, 4), (108, 0x401008)] {
        put(&mut bytes, offset, value);
    }
    for (width, height) in [(4, 2), (2, 1), (1, 1)] {
        let mut block = [0; 16];
        let indices = (0..16).fold(0u64, |bits, i| {
            // Use the literal opaque entry inside the image and literal
            // transparent in the unused columns and rows of the BC3 block.
            let selector = if i % 4 < width && i / 4 < height {
                7
            } else {
                6
            };
            bits | (selector << (16 + i * 3))
        });
        block[..8].copy_from_slice(&(indices | 0x4f1a).to_le_bytes());
        bytes.extend(block);
    }
    bytes
}

#[test]
fn tiled_bump_coverage_validates_all_addressable_mips_and_checks_budget_first() {
    let bytes = coverage_chain();
    assert!(bump_coverage::single_level_shape(&bytes).is_err());
    validate_opaque_block_alpha(&bytes, OpaqueAlphaFormats::Bc3Only, |samples| {
        assert_eq!(samples, 43);
        Ok(())
    })
    .unwrap();

    let mut bad_alpha = bytes.clone();
    let first_tail_texel = bad_alpha.len() - 16 + 2;
    bad_alpha[first_tail_texel] &= !1;
    let err = validate_opaque_block_alpha(&bad_alpha, OpaqueAlphaFormats::Bc3Only, |_| Ok(()))
        .unwrap_err();
    let err = format!("{err:#}");
    assert!(err.contains("mip level 3") && err.contains("opaque alpha"));
    let err = validate_opaque_block_alpha(&bad_alpha, OpaqueAlphaFormats::Bc3Only, |_| {
        bail!("validation budget")
    })
    .unwrap_err();
    assert_eq!(err.to_string(), "validation budget");

    let truncated = &bytes[..bytes.len() - 1];
    assert!(
        validate_opaque_block_alpha(truncated, OpaqueAlphaFormats::Bc3Only, |_| panic!(
            "preflight should reject"
        ))
        .is_err()
    );
    let mut partial = bytes[..bytes.len() - 16].to_vec();
    put(&mut partial, 28, 3);
    assert!(
        validate_opaque_block_alpha(&partial, OpaqueAlphaFormats::Bc3Only, |_| panic!(
            "preflight should reject"
        ))
        .is_err()
    );
    let mut trailer = bytes;
    trailer.push(0);
    assert!(
        validate_opaque_block_alpha(&trailer, OpaqueAlphaFormats::Bc3Only, |_| panic!(
            "preflight should reject"
        ))
        .is_err()
    );
}

#[test]
fn q32_bc2_coverage_checks_alpha_in_logical_mip_texels() {
    let mut bytes = coverage_chain();
    bytes[84..88].copy_from_slice(b"DXT3");
    for block in bytes[128..].chunks_exact_mut(16) {
        block[..8].fill(0xff);
    }
    assert!(
        validate_opaque_block_alpha(&bytes, OpaqueAlphaFormats::Bc3Only, |_| {
            panic!("BC3-only profile must refuse DXT3 before charging samples")
        })
        .is_err()
    );
    let last_block = bytes.len() - 16;
    // A 1-by-1 mip uses only the first nibble. Padding may have any alpha.
    bytes[last_block] = 0x0f;
    validate_opaque_block_alpha(&bytes, OpaqueAlphaFormats::Bc1ToBc3, |samples| {
        assert_eq!(samples, 43);
        Ok(())
    })
    .unwrap();
    bytes[last_block] = 0xfe;
    let error =
        validate_opaque_block_alpha(&bytes, OpaqueAlphaFormats::Bc1ToBc3, |_| Ok(())).unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("mip level 3") && message.contains("requires opaque alpha"));
}

#[test]
fn q32_bc1_coverage_checks_mode_and_all_logical_mip_texels() {
    let mut bytes = coverage_chain();
    let base_blocks = (bytes.len() - 128) / 16 - 3;
    bytes.truncate(128);
    put(&mut bytes, 20, (base_blocks * 8) as u32);
    bytes[84..88].copy_from_slice(b"DXT1");
    for _ in 0..base_blocks + 2 {
        // Selector 3 in four-color mode is opaque.
        bytes.extend([1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    }
    // Equal endpoints select three-color mode. Only selector 0 of this
    // 1-by-1 level addresses a logical texel.
    bytes.extend([0, 0, 0, 0, 0xfc, 0xff, 0xff, 0xff]);
    let validate = |bytes: &[u8]| {
        validate_opaque_block_alpha(bytes, OpaqueAlphaFormats::Bc1ToBc3, |samples| {
            assert_eq!(samples, 43);
            Ok(())
        })
    };
    validate(&bytes).unwrap();
    assert!(
        validate_opaque_block_alpha(&bytes, OpaqueAlphaFormats::Bc3Only, |_| {
            panic!("BC3-only profile must refuse DXT1 before charging samples")
        })
        .is_err()
    );
    assert!(validate_opaque_block_alpha(
        &bytes[..bytes.len() - 1],
        OpaqueAlphaFormats::Bc1ToBc3,
        |_| panic!("truncated payload must be refused before charging samples")
    )
    .is_err());
    let tail_selectors = bytes.len() - 4;
    bytes[tail_selectors] |= 3;
    let error = format!("{:#}", validate(&bytes).unwrap_err());
    assert!(error.contains("mip level 3") && error.contains("requires opaque alpha"));
}

#[test]
fn tiled_bump_mask_requires_coverage_and_checks_only_referenced_vertices() {
    let limits = EqgPbrLimits::default();
    let coverage = coverage_chain();
    let mut with_shininess = PROPERTIES.to_vec();
    with_shininess.push((SHININESS, 0));
    let no_fallback: Vec<_> = PROPERTIES
        .iter()
        .copied()
        .filter(|(name, _)| *name != FALLBACK)
        .collect();
    for (shader, profile, properties) in [
        (SHADER, TiledRigidMaterialProfile::Q16Groups, PROPERTIES),
        (
            materials::CHROMA_MPL_BUMP_A,
            TiledRigidMaterialProfile::Q16Groups,
            PROPERTIES,
        ),
        (SHADER, TiledRigidMaterialProfile::Q32, PROPERTIES),
        (
            materials::CHROMA_MPL_BUMP_A,
            TiledRigidMaterialProfile::Q32,
            with_shininess.as_slice(),
        ),
        (
            SHADER,
            TiledRigidMaterialProfile::Q32,
            no_fallback.as_slice(),
        ),
    ] {
        let bytes = object(shader, properties, 0.05, "Asymmetric.PNG", "coverage.dds");
        let model = libeq_eqg::mesh::parse(&bytes).unwrap();
        let mut inspects_alpha = false;
        let material = resolve_tiled_rigid_material(
            &model,
            0,
            &[0, 1, 2],
            &limits,
            profile,
            |role, _, opaque| {
                assert_eq!(opaque, role == TextureRole::Coverage);
                if opaque {
                    validate_opaque_block_alpha(
                        &coverage,
                        OpaqueAlphaFormats::Bc3Only,
                        |_| Ok(()),
                    )?;
                    inspects_alpha = true;
                }
                Ok((role == TextureRole::Diffuse).then_some(0))
            },
        )
        .unwrap();
        assert!(inspects_alpha && material.mesh_vertex_alpha);
        assert_eq!(
            material.material.alpha_mode,
            StaticAlphaMode::Mask { cutoff: 48. / 255. }
        );

        let err =
            resolve_tiled_rigid_material(&model, 0, &[0, 1, 3], &limits, profile, |_, _, _| {
                panic!("invalid vertex alpha must refuse before binding textures")
            })
            .err()
            .expect("low referenced vertex alpha must fail");
        assert!(err.to_string().contains("vertex alpha at least 96"));
    }
}

#[test]
fn q32_tiled_bump_blend_checks_coverage_keeps_low_vertex_alpha_and_uses_blend() {
    let bytes = object(
        materials::ALPHA_MPL_BUMP_AT,
        PROPERTIES,
        0.05,
        "Asymmetric.PNG",
        "coverage.dds",
    );
    let source = libeq_eqg::mesh::parse(&bytes).unwrap();
    let limits = EqgPbrLimits::default();
    let coverage = coverage_chain();
    let shade = |coverage: &[u8]| {
        let mut checked_coverage = false;
        let material = resolve_tiled_rigid_material(
            &source,
            0,
            &[0, 1, 3],
            &limits,
            TiledRigidMaterialProfile::Q32,
            |role, _, opaque| {
                assert_eq!(opaque, role == TextureRole::Coverage);
                if opaque {
                    validate_opaque_block_alpha(
                        coverage,
                        OpaqueAlphaFormats::Bc1ToBc3,
                        |_| Ok(()),
                    )?;
                    checked_coverage = true;
                }
                Ok((role == TextureRole::Diffuse).then_some(7))
            },
        )?;
        assert!(checked_coverage && material.mesh_vertex_alpha);
        assert_eq!(material.material.alpha_mode, StaticAlphaMode::Blend);
        assert_eq!(material.material.texture_index, Some(7));
        Ok::<_, anyhow::Error>(())
    };
    shade(&coverage).unwrap();
    let mut nonopaque = coverage;
    nonopaque[128] = 64;
    assert!(shade(&nonopaque).is_err());

    let without_coverage: Vec<_> = PROPERTIES
        .iter()
        .copied()
        .filter(|(name, _)| *name != COVERAGE && *name != FALLBACK)
        .collect();
    let bytes = object(
        materials::ALPHA_MPL_BUMP_AT,
        &without_coverage,
        0.05,
        "Asymmetric.PNG",
        "unused.dds",
    );
    let source = libeq_eqg::mesh::parse(&bytes).unwrap();
    let material = resolve_tiled_rigid_material(
        &source,
        0,
        &[0, 1, 3],
        &limits,
        TiledRigidMaterialProfile::Q32,
        |role, _, opaque| {
            assert!(!opaque && role != TextureRole::Coverage);
            Ok((role == TextureRole::Diffuse).then_some(7))
        },
    )
    .unwrap();
    assert!(material.mesh_vertex_alpha);
    assert_eq!(material.material.alpha_mode, StaticAlphaMode::Blend);
}
