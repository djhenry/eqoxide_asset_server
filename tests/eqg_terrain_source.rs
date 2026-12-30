use eqoxide_asset_server::eqg::terrain_source::{
    prepare_explicit_project_53rz, NamedSource, SourceError, SourceLimits, ValueOrigin,
};

const PROJECT: &[u8] = b"EQTZP\n*NAME Custom\n*QUADSPERTILE 32\n*UNITSPERVERT 5.00\n";
fn dat(tiles: &[([i32; 2], f32, u8)]) -> Vec<u8> {
    let mut b = Vec::new();
    for w in [20u32, 55, 7] {
        b.extend(w.to_le_bytes());
    }
    b.extend(b"independent-header\0");
    b.extend((tiles.len() as u32).to_le_bytes());
    for (coord, height, flag) in tiles {
        for w in [coord[0] as u32, coord[1] as u32, 123] {
            b.extend(w.to_le_bytes());
        }
        for grid in 0..3 {
            for _ in 0..1089 {
                b.extend(
                    if grid == 0 {
                        height.to_bits()
                    } else {
                        0x7fc01234u32
                    }
                    .to_le_bytes(),
                );
            }
        }
        b.extend([*flag; 1024]);
        for _ in 0..7 {
            b.extend(0u32.to_le_bytes());
        }
    }
    b
}
fn descriptor(bytes: &[u8]) -> NamedSource<'_> {
    NamedSource {
        name: b"wrong-stem.zon",
        bytes,
    }
}
fn provider(bytes: &[u8]) -> NamedSource<'_> {
    NamedSource {
        name: b"Custom.dat",
        bytes,
    }
}

#[test]
fn explicit_name_binding_defaults_direct_height_bits_and_opaque_auxiliary_grids() {
    let bytes = dat(&[([2, -3], -0.0, 0), ([8, 9], 7.0, 0)]);
    let out = prepare_explicit_project_53rz(
        descriptor(PROJECT),
        &[provider(&bytes)],
        &SourceLimits::default(),
    )
    .unwrap();
    assert_eq!(out.dat_name, b"Custom.dat");
    assert_eq!(out.descriptor_name, b"wrong-stem.zon");
    assert_eq!(out.metadata.name.value, b"Custom");
    assert_eq!(out.metadata.quads.value, 32);
    assert_eq!(out.metadata.units.value.to_bits(), 0x40a00000);
    assert_eq!(out.metadata.tile_width.to_bits(), 0x43200000);
    assert_eq!(out.metadata.version.value, 1);
    assert_eq!(out.metadata.version.origin, ValueOrigin::Default);
    assert_eq!(out.metadata.name.origin, ValueOrigin::Token(12));
    assert_eq!(out.metadata.unmodeled_values, 0);
    assert_eq!(out.dat.header().name.bytes, b"independent-header");
    assert_eq!(
        out.dat.tiles()[0].grid_bytes[1][..4],
        0x7fc01234u32.to_le_bytes()
    );
    assert_eq!(out.prepared.len(), 2);
    assert_eq!(out.prepared[0].coordinate(), [2, -3]);
    assert_eq!(
        out.prepared[0].heights()[0][0].to_bits(),
        (-0.0f32).to_bits()
    );
    assert_eq!(out.prepared[1].heights()[4][7], 7.0);
    assert_eq!(
        out.prepared[1].triangles(),
        [[1056, 32, 0], [32, 1056, 1088]]
    );
    assert_eq!(out.project.source().as_ptr(), PROJECT.as_ptr());
    assert_eq!(out.dat.source().as_ptr(), bytes.as_ptr());
}

#[test]
fn q32_v20_validates_project_v4_extents_without_changing_prepared_geometry() {
    let bytes = dat(&[([99_999, 100_000], 1., 0), ([100_000, 100_000], 2., 0)]);
    let source = [provider(&bytes)];
    let limits = SourceLimits::default();
    let header = std::str::from_utf8(PROJECT).unwrap();
    let v1 = prepare_explicit_project_53rz(descriptor(PROJECT), &source, &limits).unwrap();
    let project = format!("{header}*MIN_EXTENTS -160 0 -4 *MAX_EXTENTS 160 160 8 *VERSION 4");
    let v4 =
        prepare_explicit_project_53rz(descriptor(project.as_bytes()), &source, &limits).unwrap();
    assert_eq!(v4.metadata.version.value, 4);
    assert_eq!(v4.metadata.unmodeled_values, 0);
    assert_ne!(v1.source_id, v4.source_id);
    assert_eq!(v1.dat_hash, v4.dat_hash);
    assert_eq!(v1.prepared.len(), v4.prepared.len());
    for (old, new) in v1.prepared.iter().zip(&v4.prepared) {
        assert_eq!(old.coordinate(), new.coordinate());
        assert_eq!(old.heights(), new.heights());
        assert_eq!(old.flags(), new.flags());
        assert_eq!(old.triangles(), new.triangles());
    }

    for (extents, expected) in [
        ("*MAX_EXTENTS 160 160 8", "missing *MIN_EXTENTS"),
        (
            "*MIN_EXTENTS NaN 0 -4 *MAX_EXTENTS 160 160 8",
            "expected a finite decimal extent",
        ),
        (
            "*MIN_EXTENTS NaN 0 -4 *MIN_EXTENTS -160 0 -4 *MAX_EXTENTS 160 160 8",
            "expected a finite decimal extent",
        ),
        (
            "*MIN_EXTENTS 160 0 -4 *MAX_EXTENTS -160 160 8",
            "authored minimum exceeds maximum",
        ),
        (
            "*MIN_EXTENTS -160 0 -4 *MAX_EXTENTS 159 160 8",
            "tile envelope is outside the authored horizontal extents",
        ),
    ] {
        let project = format!("{header}{extents} *VERSION 4");
        let error = prepare_explicit_project_53rz(descriptor(project.as_bytes()), &source, &limits)
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn native_arity_consumption_and_last_effective_assignments_keep_value_offsets() {
    let project=b"EQTZP *NAME first *QUADSPERTILE 16 *UNITSPERVERT 7 *VERSION 2 *MIN_EXTENTS *NAME decoy 0 *NAME Custom *QUADSPERTILE +032 *UNITSPERVERT 005.00 *VERSION +1";
    let bytes = dat(&[]);
    let out = prepare_explicit_project_53rz(
        descriptor(project),
        &[provider(&bytes)],
        &SourceLimits::default(),
    )
    .unwrap();
    assert_eq!(out.metadata.name.value, b"Custom");
    assert_eq!(out.metadata.quads.value, 32);
    assert_eq!(out.metadata.units.value, 5.0);
    assert_eq!(out.metadata.unmodeled_values, 3);
    let off = project.windows(2).rposition(|s| s == b"+1").unwrap();
    assert_eq!(out.metadata.version.origin, ValueOrigin::Token(off));
}

#[test]
fn metadata_admission_precedes_dimension_dependent_dat_parsing() {
    for (project, key) in [
        (
            b"EQTZP *NAME Custom *QUADSPERTILE 16 *UNITSPERVERT 5".as_slice(),
            "*QUADSPERTILE",
        ),
        (
            b"EQTZP *NAME Custom *QUADSPERTILE 32 *UNITSPERVERT 5.25".as_slice(),
            "*UNITSPERVERT",
        ),
        (
            b"EQTZP *NAME Custom *QUADSPERTILE 32 *UNITSPERVERT 524289".as_slice(),
            "*UNITSPERVERT",
        ),
        (
            b"EQTZP *NAME Custom *QUADSPERTILE 32 *UNITSPERVERT 5 *VERSION 2".as_slice(),
            "*VERSION",
        ),
        (
            b"EQTZP *NAME ../Custom *QUADSPERTILE 32 *UNITSPERVERT 5".as_slice(),
            "*NAME",
        ),
    ] {
        assert!(
            matches!(prepare_explicit_project_53rz(descriptor(project),&[provider(&[])],&SourceLimits::default()),Err(SourceError::Metadata{key:k,..}) if k==key)
        );
    }
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(b"EQTZP *FUTURE *NAME Custom"),
            &[],
            &SourceLimits::default()
        ),
        Err(SourceError::UnknownDirective { offset: 6 })
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(b"EQTZP *NAME Custom *QUADSPERTILE 32"),
            &[],
            &SourceLimits::default()
        ),
        Err(SourceError::MissingField("*UNITSPERVERT"))
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(b"EQTZP *MIN_EXTENTS 0 0"),
            &[],
            &SourceLimits::default()
        ),
        Err(SourceError::TruncatedField { offset: 6 })
    ));
}

#[test]
fn exact_namespace_never_uses_descriptor_stem_case_folding_or_duplicate_fallback() {
    let bytes = dat(&[]);
    let limits = SourceLimits::default();
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[NamedSource {
                name: b"wrong-stem.dat",
                bytes: &bytes
            }],
            &limits
        ),
        Err(SourceError::MissingDat)
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[NamedSource {
                name: b"custom.dat",
                bytes: &bytes
            }],
            &limits
        ),
        Err(SourceError::MissingDat)
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&bytes), provider(&bytes)],
            &limits
        ),
        Err(SourceError::AmbiguousDat)
    ));
}

#[test]
fn byte_budgets_include_unused_resources_names_and_suffixes() {
    let bytes = dat(&[]);
    let entries = [
        provider(&bytes),
        NamedSource {
            name: b"unused",
            bytes: &[1; 8],
        },
    ];
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &entries,
            &SourceLimits {
                max_namespace_bytes: bytes.len(),
                ..SourceLimits::default()
            }
        ),
        Err(SourceError::Budget {
            resource: "namespace bytes",
            ..
        })
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &entries,
            &SourceLimits {
                max_resources: 1,
                ..SourceLimits::default()
            }
        ),
        Err(SourceError::Budget {
            resource: "resources",
            ..
        })
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&bytes)],
            &SourceLimits {
                max_name_bytes: 1,
                ..SourceLimits::default()
            }
        ),
        Err(SourceError::Budget {
            resource: "resource name bytes",
            ..
        })
    ));
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&bytes)],
            &SourceLimits {
                max_project_bytes: PROJECT.len() - 1,
                ..SourceLimits::default()
            }
        ),
        Err(SourceError::Budget {
            resource: "project bytes",
            ..
        })
    ));
    let mut project = PROJECT.to_vec();
    project.extend(b"\0opaque");
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(&project),
            &[provider(&bytes)],
            &SourceLimits::default()
        ),
        Err(SourceError::Suffix {
            resource: "project",
            bytes: 6
        })
    ));
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&extra)],
            &SourceLimits::default()
        ),
        Err(SourceError::Suffix {
            resource: "DAT",
            bytes: 1
        })
    ));
}

#[test]
fn finite_height_full_count_and_source_bit_integrity_are_required() {
    let mut bytes = dat(&[([0, 0], 2.0, 0), ([9, 9], 3.0, 0)]);
    let raw = libeq_eqg::terrain_dat::parse_packed_v20(&bytes, 32).unwrap();
    let start = raw.tiles()[1].source_range.start + 12 + 4 * 500;
    bytes[start..start + 4].copy_from_slice(&0x7fc05678u32.to_le_bytes());
    let before = bytes.clone();
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&bytes)],
            &SourceLimits::default()
        ),
        Err(SourceError::NonFiniteHeight {
            tile: 1,
            vertex: 500
        })
    ));
    assert_eq!(bytes, before);
    bytes[start..start + 4].copy_from_slice(&3f32.to_bits().to_le_bytes());
    bytes.pop();
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&bytes)],
            &SourceLimits::default()
        ),
        Err(SourceError::Dat(_))
    ));
}

#[test]
fn full_content_and_selected_names_bind_identity_without_unused_namespace_data() {
    let bytes = dat(&[([0, 0], 2.0, 0)]);
    let limits = SourceLimits::default();
    let a =
        prepare_explicit_project_53rz(descriptor(PROJECT), &[provider(&bytes)], &limits).unwrap();
    let b = prepare_explicit_project_53rz(
        descriptor(PROJECT),
        &[
            provider(&bytes),
            NamedSource {
                name: b"unused",
                bytes: b"irrelevant",
            },
        ],
        &limits,
    )
    .unwrap();
    assert_eq!(a.source_id, b.source_id);
    let c = prepare_explicit_project_53rz(
        NamedSource {
            name: b"another.zon",
            bytes: PROJECT,
        },
        &[provider(&bytes)],
        &limits,
    )
    .unwrap();
    assert_ne!(a.source_id, c.source_id);
    assert_eq!(a.descriptor_hash, c.descriptor_hash);
    let mut terminated = PROJECT.to_vec();
    terminated.push(0);
    let d = prepare_explicit_project_53rz(descriptor(&terminated), &[provider(&bytes)], &limits)
        .unwrap();
    assert_ne!(a.source_id, d.source_id);
    assert_ne!(a.descriptor_hash, d.descriptor_hash);
    assert_eq!(a.dat_hash, d.dat_hash);
}

#[test]
fn raw_coordinate_words_are_signed_bits_with_independent_admission_bounds() {
    use eqoxide_asset_server::eqg::terrain_initial_load::InitialLoadError;
    for coordinate in [[-1, -2], [-200000, 200000], [200000, -200000]] {
        let bytes = dat(&[(coordinate, 1.0, 0)]);
        let out = prepare_explicit_project_53rz(
            descriptor(PROJECT),
            &[provider(&bytes)],
            &SourceLimits::default(),
        )
        .unwrap();
        assert_eq!(out.dat.tiles()[0].coordinates, coordinate.map(|v| v as u32));
        assert_eq!(out.prepared[0].coordinate(), coordinate);
    }
    for coordinate in [[i32::MIN, 0], [0, i32::MAX], [-200001, 0], [0, 200001]] {
        let bytes = dat(&[(coordinate, 1.0, 0)]);
        assert!(matches!(prepare_explicit_project_53rz(
            descriptor(PROJECT), &[provider(&bytes)], &SourceLimits::default(),
        ), Err(SourceError::Load(InitialLoadError::Coordinate { coordinate: actual })) if actual == coordinate));
    }
}

#[test]
fn last_units_assignment_is_applied_to_a_nonempty_source() {
    let bytes = dat(&[([0, 0], 2.0, 0)]);
    for (fields, expected) in [
        ("*UNITSPERVERT 7 *UNITSPERVERT 5.00", 5.0),
        ("*UNITSPERVERT 5.00 *UNITSPERVERT 7", 7.0),
    ] {
        let project = format!("EQTZP *NAME Custom *QUADSPERTILE 32 {fields}");
        let out = prepare_explicit_project_53rz(
            descriptor(project.as_bytes()),
            &[provider(&bytes)],
            &SourceLimits::default(),
        )
        .unwrap();
        assert_eq!(out.metadata.units.value, expected);
        assert_eq!(out.metadata.tile_width, expected * 32.0);
        assert_eq!(out.prepared.len(), 1);
        assert_eq!(out.prepared[0].heights()[0][0], 2.0);
    }
}

#[test]
fn exact_name_and_raw_token_boundaries_do_not_change_resource_matching() {
    let bytes = dat(&[([0, 0], 1.0, 0)]);
    let name = "a".repeat(128);
    let project = format!("EQTZP *NAME {name} *QUADSPERTILE 32 *UNITSPERVERT 5");
    let resource_name = format!("{name}.dat");
    let out = prepare_explicit_project_53rz(
        descriptor(project.as_bytes()),
        &[NamedSource {
            name: resource_name.as_bytes(),
            bytes: &bytes,
        }],
        &SourceLimits::default(),
    )
    .unwrap();
    assert_eq!(out.dat_name, resource_name.as_bytes());
    assert_eq!(out.prepared.len(), 1);
    let too_long = format!("EQTZP *NAME {name}b *QUADSPERTILE 32 *UNITSPERVERT 5");
    assert!(matches!(
        prepare_explicit_project_53rz(
            descriptor(too_long.as_bytes()),
            &[],
            &SourceLimits::default()
        ),
        Err(SourceError::Metadata { key: "*NAME", .. })
    ));
    for (length, valid) in [(255, true), (256, false)] {
        let project = format!(
            "EQTZP *NAME Custom *QUADSPERTILE 32 *UNITSPERVERT 5 *MINLNG {}",
            "0".repeat(length)
        );
        let result = prepare_explicit_project_53rz(
            descriptor(project.as_bytes()),
            &[provider(&bytes)],
            &SourceLimits::default(),
        );
        if valid {
            assert_eq!(result.unwrap().metadata.unmodeled_values, 1);
        } else {
            assert!(matches!(
                result,
                Err(SourceError::Metadata { key: "*MINLNG", .. })
            ));
        }
    }
}

#[test]
fn unmodeled_value_errors_name_the_actual_directive() {
    let bytes = dat(&[]);
    for (directive, prefix) in [
        ("*MINLNG", ""),
        ("*MAXLAT", ""),
        ("*COVERMAPINPUTSIZE", ""),
        ("*MAX_EXTENTS", "0 0 "),
    ] {
        let project = format!(
            "EQTZP *NAME Custom *QUADSPERTILE 32 *UNITSPERVERT 5 {directive} {prefix}{}",
            "x".repeat(256)
        );
        let offset = project.rfind('x').unwrap() - 255;
        assert!(
            matches!(prepare_explicit_project_53rz(descriptor(project.as_bytes()),
            &[provider(&bytes)], &SourceLimits::default()),
            Err(SourceError::Metadata { key, offset: actual, .. }) if key == directive && actual == offset)
        );
    }
}

#[test]
fn source_identity_is_content_not_an_acceptance_or_prepared_output_cache_key() {
    let bytes = dat(&[([0, 0], 1.0, 0)]);
    let a = prepare_explicit_project_53rz(
        descriptor(PROJECT),
        &[provider(&bytes)],
        &SourceLimits::default(),
    )
    .unwrap();
    let mut relaxed = SourceLimits::default();
    relaxed.max_namespace_bytes += 1;
    relaxed.preparation.max_triangles += 1;
    let b =
        prepare_explicit_project_53rz(descriptor(PROJECT), &[provider(&bytes)], &relaxed).unwrap();
    assert_eq!(a.source_id, b.source_id);
    assert_eq!(a.prepared[0].triangles(), b.prepared[0].triangles());
    relaxed.max_namespace_bytes = bytes.len() - 1;
    assert!(matches!(
        prepare_explicit_project_53rz(descriptor(PROJECT), &[provider(&bytes)], &relaxed),
        Err(SourceError::Budget {
            resource: "namespace bytes",
            ..
        })
    ));
    let empty = dat(&[]);
    let out = prepare_explicit_project_53rz(
        descriptor(PROJECT),
        &[provider(&empty)],
        &SourceLimits::default(),
    )
    .unwrap();
    assert!(out.prepared.is_empty());
    assert!(out.dat.tiles().is_empty());
}

fn archive(members: &[(&str, &[u8])]) -> (tempfile::TempDir, std::path::PathBuf) {
    use libeq_pfs::PfsWriter;
    use std::io::Cursor;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("tiles.eqg");
    let mut pfs = PfsWriter::create(std::fs::File::create(&path).unwrap()).unwrap();
    for &(name, bytes) in members {
        pfs.insert(name, Cursor::new(bytes)).unwrap();
    }
    pfs.finish().unwrap();
    (tmp, path)
}

#[test]
fn archive_inspection_uses_project_name_in_the_selected_archive() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_archive_terrain_53rz;

    let bytes = dat(&[([100_001, 99_999], 0.0, 0), ([100_004, 100_006], 7.0, 0)]);
    let (_tmp, path) = archive(&[
        ("Source.zon", PROJECT),
        ("Source.dat", b"wrong provider"),
        ("Custom.dat", &bytes),
    ]);
    let observed = inspect_archive_terrain_53rz(&path, "source.ZON").unwrap();
    let repeated = inspect_archive_terrain_53rz(&path, "Source.zon").unwrap();
    assert_eq!(observed, repeated);
    assert_eq!(observed.descriptor_member, "Source.zon");
    assert_eq!(observed.dat_member, "Custom.dat");
    assert_eq!(observed.project.name, "Custom");
    assert_eq!(observed.project.units_per_vertex, 5.0);
    assert_eq!(observed.project.quads_per_tile, 32);
    assert!(observed.project.version_defaulted);
    assert_eq!(observed.counted_tiles, 2);
    assert_eq!(observed.prepared_tiles, 2);
    assert_eq!(observed.emitted_triangles, 4);
    assert_eq!(
        observed.tile_coordinate_bounds.unwrap().min,
        [100_001, 99_999]
    );
    let direct = prepare_explicit_project_53rz(
        NamedSource {
            name: b"Source.zon",
            bytes: PROJECT,
        },
        &[provider(&bytes)],
        &SourceLimits::default(),
    )
    .unwrap();
    assert_eq!(
        observed.source_id,
        blake3::Hash::from_bytes(direct.source_id).to_hex().as_str()
    );
    assert!(observed
        .prepared_geometry_sha256
        .bytes()
        .all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn archive_inspection_refuses_missing_case_mismatched_and_ambiguous_providers() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_archive_terrain_53rz;

    let bytes = dat(&[]);
    for (members, diagnostic) in [
        (
            vec![("Entry.zon", PROJECT), ("Entry.dat", bytes.as_slice())],
            "missing exact",
        ),
        (
            vec![("Entry.zon", PROJECT), ("custom.dat", bytes.as_slice())],
            "exact spelling",
        ),
        (
            vec![
                ("Entry.zon", PROJECT),
                ("Custom.dat", bytes.as_slice()),
                ("CUSTOM.DAT", bytes.as_slice()),
            ],
            "ambiguous ASCII-case-equivalent archive members",
        ),
    ] {
        let (_tmp, path) = archive(&members);
        let error = inspect_archive_terrain_53rz(&path, "Entry.zon").unwrap_err();
        assert!(format!("{error:#}").contains(diagnostic), "{error:#}");
    }
}

#[test]
fn archive_inspection_refuses_unsafe_descriptor_and_unsupported_dat() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_archive_terrain_53rz;

    let mut bytes = dat(&[]);
    bytes[0..4].copy_from_slice(&21u32.to_le_bytes());
    let (_tmp, path) = archive(&[("Entry.zon", PROJECT), ("Custom.dat", &bytes)]);
    for (member, diagnostic) in [
        ("../Entry.zon", "unsafe resource name"),
        ("Entry.zon", "version"),
    ] {
        let error = inspect_archive_terrain_53rz(&path, member).unwrap_err();
        assert!(format!("{error:#}").contains(diagnostic), "{error:#}");
    }
}

const PROJECT_Q16: &[u8] = b"EQTZP
*NAME Custom
*QUADSPERTILE 16
*UNITSPERVERT 4.0
*VERSION 4
*MIN_EXTENTS -64 -64 -200.5
*MAX_EXTENTS 128 128 200.5
";

fn dat_v21(tiles: &[([i32; 2], Option<[u32; 4]>)]) -> Vec<u8> {
    dat_v21_with_layers(tiles, &[])
}

fn dat_v21_with_layers(tiles: &[([i32; 2], Option<[u32; 4]>)], names: &[&str]) -> Vec<u8> {
    dat_v21_with_heights(tiles, names, |_, _, _| 5.0)
}

fn single_unmarked_q16_dat_v20(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes[..4].copy_from_slice(&20_u32.to_le_bytes());
    let extension_start = 12 + b"v21-header\0".len() + 4 + 12 + 3 * 289 * 4 + 256 + 4;
    assert_eq!(bytes[extension_start + 4], 0);
    bytes.drain(extension_start..extension_start + 5);
    bytes
}

fn dat_v21_with_heights(
    tiles: &[([i32; 2], Option<[u32; 4]>)],
    names: &[&str],
    height: impl Fn([i32; 2], usize, usize) -> f32,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [21u32, 0, 7] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(b"v21-header\0");
    bytes.extend((tiles.len() as u32).to_le_bytes());
    for &(coordinate, rectangle) in tiles {
        for word in [coordinate[0] as u32, coordinate[1] as u32, 123] {
            bytes.extend(word.to_le_bytes());
        }
        for y in 0..17 {
            for x in 0..17 {
                bytes.extend(height(coordinate, x, y).to_le_bytes());
            }
        }
        for _ in 0..2 * 289 {
            bytes.extend(5.0_f32.to_le_bytes());
        }
        let mut flags = [4; 256];
        flags[7 * 16 + 11] = 5;
        bytes.extend(flags);
        bytes.extend(2.0_f32.to_le_bytes());
        bytes.extend(91_u32.to_le_bytes());
        bytes.push(if rectangle.is_some() { 128 } else { 0 });
        for word in rectangle.into_iter().flatten() {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend((names.len() as u32).to_le_bytes());
        for (index, name) in names.iter().enumerate() {
            bytes.extend(name.as_bytes());
            bytes.push(0);
            if index > 0 {
                bytes.extend(2_u32.to_le_bytes());
                bytes.extend([0, 64, 128, 255]);
            }
        }
        for _ in 0..4 {
            bytes.extend(0_u32.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn tiled_direct_placement_uses_packed_anchor_elevation_and_actor_rotation() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_archive_direct_placements_53rz, inspect_q16_archive_direct_placements_53rz,
    };
    use glam::{Mat4, Vec3};

    fn direct_record(mut dat: Vec<u8>, anchor: [i32; 2], scale: [f32; 3]) -> Vec<u8> {
        dat.truncate(dat.len() - 4 * 4);
        dat.extend(1u32.to_le_bytes());
        dat.extend(b"Post\0variant\0");
        for coordinate in anchor {
            dat.extend(coordinate.to_le_bytes());
        }
        for value in [181.25_f32, -5.5, -13.0, 17.0, 31.0, -47.0]
            .into_iter()
            .chain(scale)
        {
            dat.extend(value.to_le_bytes());
        }
        dat.push(219);
        dat.extend([0; 3 * 4]);
        dat
    }

    let tile = [100_000, 100_000];
    let cases = [
        (
            false,
            PROJECT,
            dat(&[(tile, 5., 0)]),
            [501.25, -165.5, -13.],
        ),
        (
            true,
            PROJECT_Q16,
            dat_v21(&[(tile, None)]),
            [309.25, -69.5, -13.],
        ),
    ];
    for (q16, project, dat, expected_position) in cases {
        let source = direct_record(dat.clone(), [100_002, 99_999], [2.; 3]);
        let (_tmp, path) = archive(&[
            ("Project.zon", project),
            ("Custom.dat", &source),
            ("PoST.MOD", b"opaque model"),
        ]);
        let placements = if q16 {
            inspect_q16_archive_direct_placements_53rz(&path, "project.zon")
                .unwrap()
                .direct_placements
        } else {
            inspect_archive_direct_placements_53rz(&path, "project.zon")
                .unwrap()
                .direct_placements
        };
        let [placement] = placements.as_slice() else {
            panic!("expected one direct placement")
        };
        assert_eq!(&source[placement.source_offset..][..5], b"Post\0");
        assert_eq!(placement.containing_tile, tile);
        assert_eq!(placement.anchor_tile, [100_002, 99_999]);
        assert_eq!(placement.source_byte, 219);
        assert_eq!(placement.model_member.as_deref(), Some("PoST.MOD"));
        assert_eq!(placement.position, expected_position);
        assert_eq!(placement.angles_degrees, [17., 31., -47.]);
        assert_eq!(placement.scale, 2.);
        let m = Mat4::from_cols_array_2d(&placement.actor_to_source_world);
        let origin = Vec3::from_array(expected_position);
        assert_eq!(m.transform_point3(Vec3::ZERO), origin);
        // Basis vectors independently evaluated from the native actor's mixed-angle arithmetic.
        let expected_columns = [
            Vec3::new(0.5845867, -0.6268925, 0.5150381),
            Vec3::new(0.5967, 0.7623274, 0.2506115),
            Vec3::new(-0.5497341, 0.1608191, 0.8197132),
        ];
        for (axis, expected) in [Vec3::X, Vec3::Y, Vec3::Z]
            .into_iter()
            .zip(expected_columns)
        {
            assert!(m.transform_vector3(axis).abs_diff_eq(2. * expected, 1.0e-6));
        }
        if q16 {
            for (anchor, scale, message) in [
                ([100_002, 99_999], [1., 2., 1.], "positive uniform scale"),
                (
                    [i32::MIN, 99_999],
                    [2.; 3],
                    "anchor offset exceeds signed 32-bit range",
                ),
            ] {
                let bad = direct_record(dat.clone(), anchor, scale);
                let (_tmp, path) = archive(&[("Project.zon", project), ("Custom.dat", &bad)]);
                let error =
                    inspect_q16_archive_direct_placements_53rz(&path, "project.zon").unwrap_err();
                let error = format!("{error:#}");
                assert!(error.contains("tile [100000, 100000]"));
                assert!(error.contains(message));
            }
        }
    }
}

#[test]
fn tiled_placement_inventory_uses_exact_local_members_and_preserves_missing_names() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_archive_placement_sources_53rz, inspect_q16_archive_placement_sources_53rz,
    };
    use serde_json::json;

    fn placement_sections(mut dat: Vec<u8>) -> Vec<u8> {
        dat.truncate(dat.len() - 4 * 4);
        dat.extend(3u32.to_le_bytes());
        for name in [b"Post".as_slice(), b"Post", b"\xff"] {
            dat.extend(name);
            dat.extend([0; 47]);
        }
        dat.extend(0u32.to_le_bytes());
        dat.extend(0u32.to_le_bytes());
        dat.extend(3u32.to_le_bytes());
        for name in [b"Set".as_slice(), b"set", b"missing"] {
            dat.extend(name);
            dat.extend([0; 49]);
        }
        dat
    }

    for (q16, project, dat) in [
        (false, PROJECT, dat(&[([100_000, 100_000], 5., 0)])),
        (true, PROJECT_Q16, dat_v21(&[([100_000, 100_000], None)])),
    ] {
        let source = placement_sections(dat);
        let group = b"*BEGIN_OBJECTGROUP *BEGIN_OBJECT *NAME Post *FILE alias post.mod \
                      *FILE other missing.mod *END_OBJECT *END_OBJECTGROUP";
        let (_tmp, path) = archive(&[
            ("Project.zon", project),
            ("Custom.dat", &source),
            ("PoST.MOD", b"opaque model"),
            ("Set.TOG", group),
            ("unreferenced.tog", b"unsupported grammar"),
        ]);
        let report = if q16 {
            serde_json::to_value(
                inspect_q16_archive_placement_sources_53rz(&path, "project.zon").unwrap(),
            )
            .unwrap()
        } else {
            serde_json::to_value(
                inspect_archive_placement_sources_53rz(&path, "project.zon").unwrap(),
            )
            .unwrap()
        };
        assert_eq!(report["schema"], "eqg-terrain-placement-sources-v1");
        let placements = &report["placements"];
        assert_eq!(placements["section_a_records"], 3);
        assert_eq!(placements["section_d_records"], 3);
        assert_eq!(
            placements["model_candidates"],
            json!([
                {"name":"Post","records":2,"member":"PoST.MOD"},
                {"name":[255],"records":1,"member":null}
            ])
        );
        assert_eq!(
            placements["group_candidates"],
            json!([
                {"name":"Set","records":1,"member":"Set.TOG"},
                {"name":"missing","records":1,"member":null},
                {"name":"set","records":1,"member":"Set.TOG"}
            ])
        );
        assert_eq!(
            placements["definitions"],
            json!([
                {"member":"Set.TOG","object_blocks":1,"files":[
                    {"first_operand":"alias","second_operand":"post.mod","records":1,"member":"PoST.MOD"},
                    {"first_operand":"other","second_operand":"missing.mod","records":1,"member":null}
                ]}
            ])
        );
        if q16 {
            let (_tmp, malformed) = archive(&[
                ("Project.zon", project),
                ("Custom.dat", &source),
                ("Set.TOG", b"*BEGIN_OBJECTGROUP *BEGIN_AREA"),
            ]);
            let error =
                inspect_q16_archive_placement_sources_53rz(&malformed, "Project.zon").unwrap_err();
            assert!(format!("{error:#}").contains("reading referenced TOG \"Set.TOG\""));
        }
    }
}

#[test]
fn q16_water_sheets_preserve_dat_order_and_decode_world_extents() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_water_sheets_53rz;
    use sha2::{Digest, Sha256};

    let bytes = dat_v21(&[
        (
            [100_001, 99_999],
            Some([-2.5_f32, 22.0, 8.5, 70.0].map(f32::to_bits)),
        ),
        ([100_000, 100_000], None),
        (
            [99_999, 100_001],
            Some([1.0_f32, 32.0, 0.0, 18.0].map(f32::to_bits)),
        ),
    ]);
    let catalog = b"*BEGIN_WATERSHEETDATA\r\n*END_WATERSHEETDATA\r\n";
    let (_tmp, path) = archive(&[
        ("Entry.zon", PROJECT_Q16),
        ("Custom.dat", &bytes),
        ("Water.DAT", catalog),
    ]);
    let report = inspect_q16_archive_water_sheets_53rz(&path, "entry.ZON").unwrap();
    assert_eq!(report.terrain.tiles_with_rectangles, 2);
    let local = report.water_dat.unwrap();
    assert_eq!(local.member, "Water.DAT");
    assert_eq!(local.bytes, catalog.len());
    assert_eq!(local.sha256, format!("{:x}", Sha256::digest(catalog)));

    let [first, second] = report.water_sheets.as_slice() else {
        panic!("expected two marked sheets");
    };
    assert_eq!(first.tile, [100_001, 99_999]);
    assert_eq!(first.marker, 128);
    assert_eq!(first.material_id, 91);
    assert_eq!(first.local_min_xy, [-2.5, 8.5]);
    assert_eq!(first.local_max_xy, [22.0, 70.0]);
    assert_eq!(first.world_min_xy, [61.5, -55.5]);
    assert_eq!(first.world_max_xy, [86.0, 6.0]);
    assert_eq!(first.surface_z, 2.0);
    assert_eq!(
        &bytes[first.source_offset..first.source_offset + 5],
        &[91, 0, 0, 0, 128]
    );
    assert!(second.source_offset > first.source_offset);
    assert_eq!(second.tile, [99_999, 100_001]);
    assert_eq!(second.world_min_xy, [-63.0, 64.0]);

    let (_tmp, no_catalog) = archive(&[("Entry.zon", PROJECT_Q16), ("Custom.dat", &bytes)]);
    let report = inspect_q16_archive_water_sheets_53rz(&no_catalog, "Entry.zon").unwrap();
    assert!(report.water_dat.is_none());
    assert_eq!(report.water_sheets.len(), 2);

    let dry = dat_v21(&[([100_000, 100_000], None)]);
    let (_tmp, path) = archive(&[("Entry.zon", PROJECT_Q16), ("Custom.dat", &dry)]);
    let report = inspect_q16_archive_water_sheets_53rz(&path, "Entry.zon").unwrap();
    assert!(report.water_dat.is_none() && report.water_sheets.is_empty());
}

#[test]
fn q16_water_sheets_refuse_invalid_bounds_and_height() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_water_sheets_53rz;

    let cases = [
        ([1.0, 0.0, 0.0, 1.0], "strictly ordered"),
        ([0.0, 1.0, 0.0, f32::NAN], "non-finite"),
        ([0.0, f32::from_bits(1), 0.0, 1.0], "collapse"),
    ];
    for (bounds, expected) in cases {
        let bytes = dat_v21(&[([100_001, 100_000], Some(bounds.map(f32::to_bits)))]);
        let (_tmp, path) = archive(&[("Entry.zon", PROJECT_Q16), ("Custom.dat", &bytes)]);
        let error = inspect_q16_archive_water_sheets_53rz(&path, "Entry.zon").unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
    let mut bytes = dat_v21(&[(
        [100_001, 100_000],
        Some([0.0_f32, 1.0, 0.0, 1.0].map(f32::to_bits)),
    )]);
    let height = 12 + b"v21-header\0".len() + 4 + 12 + 3 * 289 * 4 + 256;
    bytes[height..height + 4].copy_from_slice(&f32::INFINITY.to_le_bytes());
    let (_tmp, path) = archive(&[("Entry.zon", PROJECT_Q16), ("Custom.dat", &bytes)]);
    let error = inspect_q16_archive_water_sheets_53rz(&path, "Entry.zon").unwrap_err();
    assert!(
        format!("{error:#}").contains("non-finite water"),
        "{error:#}"
    );
}

const WATER_SURFACE: &str = r"*FRESNELBIAS .1 *FRESNELPOWER 7 *REFLECTIONAMOUNT .2 *UVSCALE 1.5
*REFLECTIONCOLOR 1 .8 .7 1 *WATERCOLOR1 .1 .2 .3 .4 *WATERCOLOR2 .4 .3 .2 .1
*NORMALMAP Textures\Ripples.dds *ENVIRONMENTMAP Sky\Clouds.dds";

#[test]
fn q16_water_catalog_uses_first_matching_index_and_retains_named_sheets() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_water_catalog_53rz;

    let bounds = [0.0_f32, 12.0, 2.0, 19.0].map(f32::to_bits);
    let bytes = dat_v21(&[
        ([100_001, 100_000], Some(bounds)),
        ([100_000, 100_000], Some(bounds)),
    ]);
    let later_surface = WATER_SURFACE.replace("*UVSCALE 1.5", "*UVSCALE 0.5");
    let catalog = format!(
        "*BEGIN_WATERSHEETS *WATERSHEET Lake *MINX -5 *MAXX 9 *MINY 2 *MAXY 16 *ZHEIGHT 3
        {WATER_SURFACE} *END_SHEET *END_WATERSHEETS
        *BEGIN_WATERSHEETDATA
        *WATERSHEETDATA *INDEX 91 {WATER_SURFACE} *ENDWATERSHEETDATA
        *WATERSHEETDATA *INDEX 91 {later_surface} *ENDWATERSHEETDATA
        *END_WATERSHEETDATA"
    );
    let (_tmp, path) = archive(&[
        ("Entry.zon", PROJECT_Q16),
        ("Custom.dat", &bytes),
        ("Water.DAT", catalog.as_bytes()),
    ]);
    let report = inspect_q16_archive_water_catalog_53rz(&path, "entry.ZON").unwrap();
    assert_eq!(report.source.water_dat.unwrap().member, "Water.DAT");
    let catalog = report.catalog.unwrap();
    let [named] = catalog.named_sheets.as_slice() else {
        panic!("expected one named sheet");
    };
    assert_eq!(named.name, "Lake");
    assert_eq!(named.authored_min_xy, [-5.0, 2.0]);
    assert_eq!(named.authored_max_xy, [9.0, 16.0]);
    assert_eq!(named.surface_z, 3.0);
    assert_eq!(named.surface.water_color2, [0.4, 0.3, 0.2, 0.1]);
    assert_eq!(named.surface.normal_map, r"Textures\Ripples.dds");

    let [first, later] = catalog.indexed_materials.as_slice() else {
        panic!("expected both records for index 91");
    };
    assert_eq!(first.material_id, 91);
    assert_eq!(later.material_id, 91);
    assert_eq!(first.surface.uv_scale, 1.5);
    assert_eq!(later.surface.uv_scale, 0.5);
    assert!(first.source_offset < later.source_offset);
    let [binding] = report.tile_materials.as_slice() else {
        panic!("expected one material binding");
    };
    assert_eq!(binding.material_id, 91);
    assert_eq!(binding.tile_count, 2);
    assert_eq!(binding.catalog_offset, Some(first.source_offset));
}

#[test]
fn q16_water_catalog_keeps_missing_bindings_and_reports_malformed_catalogs() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_q16_archive_water_catalog_53rz, inspect_q16_archive_water_sheets_53rz,
    };

    let bytes = dat_v21(&[(
        [100_000, 100_000],
        Some([0.0_f32, 1.0, 0.0, 1.0].map(f32::to_bits)),
    )]);
    let (_tmp, no_catalog) = archive(&[("Entry.zon", PROJECT_Q16), ("Custom.dat", &bytes)]);
    let report = inspect_q16_archive_water_catalog_53rz(&no_catalog, "Entry.zon").unwrap();
    assert!(report.catalog.is_none());
    assert_eq!(report.tile_materials[0].tile_count, 1);
    assert_eq!(report.tile_materials[0].catalog_offset, None);

    let empty = b"*BEGIN_WATERSHEETDATA *END_WATERSHEETDATA";
    let (_tmp, path) = archive(&[
        ("Entry.zon", PROJECT_Q16),
        ("Custom.dat", &bytes),
        ("water.dat", empty),
    ]);
    let report = inspect_q16_archive_water_catalog_53rz(&path, "Entry.zon").unwrap();
    assert!(report.catalog.unwrap().indexed_materials.is_empty());
    assert_eq!(report.tile_materials[0].catalog_offset, None);

    for (fields, expected) in [
        (
            "*INDEX 91".to_owned(),
            "missing Water.dat property *FRESNELBIAS",
        ),
        (
            format!("*INDEX 91 *INDEX 92 {WATER_SURFACE}"),
            "repeated Water.dat property *INDEX",
        ),
        (
            format!(
                "*INDEX 91 {}",
                WATER_SURFACE.replace("*UVSCALE 1.5", "*UVSCALE NaN")
            ),
            "expected a finite decimal at Water.dat byte",
        ),
    ] {
        let catalog = format!(
            "*BEGIN_WATERSHEETDATA *WATERSHEETDATA {fields} *ENDWATERSHEETDATA *END_WATERSHEETDATA"
        );
        let (_tmp, path) = archive(&[
            ("Entry.zon", PROJECT_Q16),
            ("Custom.dat", &bytes),
            ("water.dat", catalog.as_bytes()),
        ]);
        let error = inspect_q16_archive_water_catalog_53rz(&path, "Entry.zon").unwrap_err();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(inspect_q16_archive_water_sheets_53rz(&path, "Entry.zon").is_ok());
    }
}

#[test]
fn q16_water_preview_bakes_selected_rectangles_with_shared_editable_material() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q16_archive_visual_preview_with_options_53rz, Q16PreviewOptions, Q16PreviewRegion,
        },
        static_scene::{
            write_static_visual_with_pbr_bindings, StaticMaterialProfile, StaticPbrBindings,
        },
    };

    let tiles = [[100_000, 100_000], [100_001, 100_000], [100_000, 100_001]];
    let bounds = [3.0_f32, 10.0, 4.0, 16.0].map(f32::to_bits);
    let dat = dat_v21_with_layers(&tiles.map(|tile| (tile, Some(bounds))), &["Ground"]);
    let ground = ecosystem(&[("Ground", "cover.dds")]);
    let catalog = format!(
        "*BEGIN_WATERSHEETDATA *WATERSHEETDATA *INDEX 91 {WATER_SURFACE}
         *ENDWATERSHEETDATA *END_WATERSHEETDATA"
    );
    let fixture = |catalog: &str| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat),
            ("Ground.eco", ground.as_bytes()),
            ("cover.dds", &solid_bc1(0xffff)),
            ("dust.dds", &solid_bc1(0xffff)),
            ("wind.dds", &solid_bc1(0xffff)),
            ("water.dat", catalog.as_bytes()),
        ])
    };
    let bake = |path: &std::path::Path, include_water_sheets| {
        build_q16_archive_visual_preview_with_options_53rz(
            path,
            "Project.zon",
            Q16PreviewRegion {
                min: tiles[0],
                max: tiles[1],
            },
            17,
            Q16PreviewOptions {
                include_water_sheets,
                ..Default::default()
            },
        )
    };
    let (tmp, path) = fixture(&catalog);
    let plain = bake(&path, false).unwrap();
    let water = bake(&path, true).unwrap();
    assert!(plain.stats.water_sheets.is_none());
    let stats = water.stats.water_sheets.as_ref().unwrap();
    assert_eq!(stats.sheets, 2);
    assert_eq!(stats.triangles, 4);
    assert_eq!(stats.material_ids, [91]);
    assert_ne!(plain.bake_revision, water.bake_revision);
    assert_eq!(
        water.material_profile,
        StaticMaterialProfile::ScalarPbrHdrBlendV1
    );

    let glb = tmp.path().join("water.glb");
    write_static_visual_with_pbr_bindings(
        &water.scene,
        &water.material_policy,
        water.material_profile,
        StaticPbrBindings {
            emission: &Default::default(),
            normal_textures: &water.normal_textures,
        },
        &water.bake_revision,
        &glb,
    )
    .unwrap();
    let (doc, buffers, _) = gltf::import(glb).unwrap();
    let material = doc
        .materials()
        .find(|m| m.name() == Some("Water 91"))
        .unwrap();
    assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Blend);
    assert!(material.double_sided());
    let pbr = material.pbr_metallic_roughness();
    assert_eq!(pbr.metallic_factor(), 0.0);
    assert_eq!(pbr.roughness_factor(), 0.2);
    assert_eq!(pbr.base_color_factor(), [0.25, 0.25, 0.25, 0.25 * 0.55]);
    let sheets: Vec<_> = doc
        .meshes()
        .filter(|mesh| {
            mesh.name()
                .is_some_and(|name| name.starts_with("Water sheet "))
        })
        .collect();
    assert_eq!(sheets.len(), 2);
    for (index, mesh) in sheets.into_iter().enumerate() {
        let primitive = mesh.primitives().next().unwrap();
        assert_eq!(primitive.material().index(), material.index());
        let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
        let x = 64.0 * index as f32;
        assert_eq!(
            reader.read_positions().unwrap().collect::<Vec<_>>(),
            [
                [x + 3., 2., -4.],
                [x + 10., 2., -4.],
                [x + 10., 2., -16.],
                [x + 3., 2., -16.]
            ]
        );
        assert_eq!(
            reader.read_normals().unwrap().collect::<Vec<_>>(),
            [[0., 1., 0.]; 4]
        );
        assert_eq!(
            reader
                .read_indices()
                .unwrap()
                .into_u32()
                .collect::<Vec<_>>(),
            [0, 1, 2, 0, 2, 3]
        );
    }
    let (_tmp, missing) = fixture(&catalog.replace("*INDEX 91", "*INDEX 92"));
    let error = bake(&missing, true).unwrap_err();
    assert!(format!("{error:#}").contains("missing Water.dat index 91"));
    assert!(bake(&missing, false).is_ok());
}

#[test]
fn q16_water_normal_preview_uses_explicit_dds_and_world_continuous_uvs() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q16_archive_visual_preview_with_options_53rz, Q16NormalMapY, Q16PreviewOptions,
            Q16PreviewRegion, Q16WaterNormalOptions, Q16WaterNormalSource,
        },
        static_scene::{write_static_visual_with_pbr_bindings, StaticPbrBindings},
    };

    let tiles = [[99_999, 100_001], [100_000, 100_001]];
    let bounds = [0.0_f32, 64.0, 0.0, 64.0].map(f32::to_bits);
    let dat = dat_v21_with_layers(&tiles.map(|tile| (tile, Some(bounds))), &["Ground"]);
    let ground = ecosystem(&[("Ground", "cover.dds")]);
    let catalog = format!(
        "*BEGIN_WATERSHEETDATA *WATERSHEETDATA *INDEX 91 {WATER_SURFACE}
         *ENDWATERSHEETDATA *END_WATERSHEETDATA"
    );
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ground.eco", ground.as_bytes()),
        ("cover.dds", &solid_bc1(0xffff)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", &solid_bc1(0xffff)),
        ("water.dat", catalog.as_bytes()),
    ]);
    let file = tmp.path().join("external.dds");
    std::fs::write(&file, rgba32_dds(1, 1, &[[131, 160, 240, 9]])).unwrap();
    let source = Q16WaterNormalSource {
        reference: "textures/ripples.DDS".into(),
        file: file.clone(),
    };
    let bake = |sources, normal_map_y| {
        build_q16_archive_visual_preview_with_options_53rz(
            &path,
            "Project.zon",
            Q16PreviewRegion {
                min: tiles[0],
                max: tiles[1],
            },
            17,
            Q16PreviewOptions {
                include_water_sheets: true,
                water_normals: Some(Q16WaterNormalOptions {
                    sources,
                    normal_map_y,
                }),
                ..Default::default()
            },
        )
    };
    let sources = [source];
    let original = bake(&sources, Q16NormalMapY::DecreasingV).unwrap();
    let flipped = bake(&sources, Q16NormalMapY::IncreasingV).unwrap();
    assert_ne!(original.bake_revision, flipped.bake_revision);
    assert_eq!(flipped.normal_textures.len(), 1);
    let stats = flipped
        .stats
        .water_sheets
        .as_ref()
        .unwrap()
        .normals
        .as_ref()
        .unwrap();
    assert_eq!(stats.textures.len(), 1);
    assert_eq!(stats.textures[0].dimensions, [1, 1]);
    assert_eq!(stats.textures[0].reference, r"Textures\Ripples.dds");

    let glb = tmp.path().join("water-normal.glb");
    let report = write_static_visual_with_pbr_bindings(
        &flipped.scene,
        &flipped.material_policy,
        flipped.material_profile,
        StaticPbrBindings {
            emission: &Default::default(),
            normal_textures: &flipped.normal_textures,
        },
        &flipped.bake_revision,
        &glb,
    )
    .unwrap();
    assert!(report
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == "pbr-normal-texture-v1"));
    let (doc, buffers, images) = gltf::import(glb).unwrap();
    let mut meshes = doc.meshes().filter(|mesh| {
        mesh.name()
            .is_some_and(|name| name.starts_with("Water sheet "))
    });
    for (lo, hi) in [(0.5, 2.0), (0.0, 1.5)] {
        let primitive = meshes.next().unwrap().primitives().next().unwrap();
        let binding = primitive.material().normal_texture().unwrap();
        assert_eq!(binding.tex_coord(), 0);
        assert_eq!(
            &images[binding.texture().source().index()].pixels,
            &[131, 95, 240]
        );
        let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
        assert_eq!(
            reader
                .read_tex_coords(0)
                .unwrap()
                .into_f32()
                .collect::<Vec<_>>(),
            [[lo, 0.5], [hi, 0.5], [hi, 2.0], [lo, 2.0]]
        );
    }
    assert!(meshes.next().is_none());

    std::fs::write(file, rgba32_dds(1, 1, &[[128, 128, 255, 255]])).unwrap();
    let changed = bake(&sources, Q16NormalMapY::DecreasingV).unwrap();
    assert_ne!(changed.bake_revision, original.bake_revision);
    let wrong = [Q16WaterNormalSource {
        reference: "other.dds".into(),
        ..sources[0].clone()
    }];
    let error = bake(&wrong, Q16NormalMapY::DecreasingV).unwrap_err();
    assert!(format!("{error:#}").contains("no DDS binding for Water.dat normal reference"));
}

#[test]
fn q16_named_water_preview_clips_inline_sheets_to_the_selected_tile_envelope() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q16_archive_visual_preview_with_options_53rz, Q16PreviewOptions, Q16PreviewRegion,
        },
        static_scene::{write_static_visual_with_pbr_bindings, StaticPbrBindings},
    };

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_layers(
        &[(tile, Some([14.0_f32, 18.0, 9.0, 14.0].map(f32::to_bits)))],
        &["Ground"],
    );
    let ground = ecosystem(&[("Ground", "cover.dds")]);
    let catalog = format!(
        "*BEGIN_WATERSHEETS
         *WATERSHEET Shoal *MINX -8 *MAXX 70 *MINY 20 *MAXY 34 *ZHEIGHT -3
         {WATER_SURFACE} *END_SHEET
         *WATERSHEET Outside *MINX 64 *MAXX 80 *MINY 0 *MAXY 60 *ZHEIGHT 9
         {WATER_SURFACE} *END_SHEET *END_WATERSHEETS
         *BEGIN_WATERSHEETDATA *WATERSHEETDATA *INDEX 91 {WATER_SURFACE}
         *ENDWATERSHEETDATA *END_WATERSHEETDATA"
    );
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ground.eco", ground.as_bytes()),
        ("cover.dds", &solid_bc1(0xffff)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", &solid_bc1(0xffff)),
        ("water.dat", catalog.as_bytes()),
    ]);
    let bake = |include_water_sheets, include_named_water_sheets| {
        build_q16_archive_visual_preview_with_options_53rz(
            &path,
            "Project.zon",
            Q16PreviewRegion {
                min: tile,
                max: tile,
            },
            17,
            Q16PreviewOptions {
                include_water_sheets,
                include_named_water_sheets,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let tiled = bake(true, false);
    let named = bake(false, true);
    let both = bake(true, true);
    assert_ne!(named.bake_revision, tiled.bake_revision);
    assert_ne!(both.bake_revision, named.bake_revision);
    assert!(tiled.stats.water_sheets.unwrap().named_sheets.is_none());
    let named_stats = named.stats.water_sheets.as_ref().unwrap();
    assert_eq!(named_stats.sheets, 1);
    assert!(named_stats.material_ids.is_empty());
    let stats = both.stats.water_sheets.as_ref().unwrap();
    assert_eq!((stats.sheets, stats.triangles), (2, 4));
    assert_eq!(stats.material_ids, [91]);
    let [sheet] = stats.named_sheets.as_deref().unwrap() else {
        panic!("expected one named sheet intersecting the tile");
    };
    assert_eq!(sheet.name, "Shoal");
    assert_eq!(
        sheet.source_offset,
        catalog.find("*WATERSHEET Shoal").unwrap()
    );
    assert_eq!(sheet.world_min_xy, [0.0, 20.0]);
    assert_eq!(sheet.world_max_xy, [64.0, 34.0]);
    assert_eq!(sheet.surface_z, -3.0);

    let glb = tmp.path().join("named-water.glb");
    write_static_visual_with_pbr_bindings(
        &both.scene,
        &both.material_policy,
        both.material_profile,
        StaticPbrBindings {
            emission: &Default::default(),
            normal_textures: &both.normal_textures,
        },
        &both.bake_revision,
        &glb,
    )
    .unwrap();
    let (doc, buffers, _) = gltf::import(glb).unwrap();
    let mesh = doc
        .meshes()
        .find(|m| {
            m.name()
                .is_some_and(|name| name.starts_with("Named water sheet Shoal"))
        })
        .unwrap();
    let primitive = mesh.primitives().next().unwrap();
    assert_eq!(
        primitive.material().alpha_mode(),
        gltf::material::AlphaMode::Blend
    );
    assert!(primitive
        .material()
        .name()
        .unwrap()
        .starts_with("Named water Shoal"));
    let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
    assert_eq!(
        reader.read_positions().unwrap().collect::<Vec<_>>(),
        [
            [0., -3., -20.],
            [64., -3., -20.],
            [64., -3., -34.],
            [0., -3., -34.]
        ]
    );
}

#[test]
fn q16_packed_v20_uses_shared_preview_geometry_and_named_water() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q16_archive_visual_preview_with_options_53rz, inspect_q16_archive_terrain_53rz,
        inspect_q16_v20_archive_terrain_53rz, Q16DatVersion, Q16PreviewOptions, Q16PreviewRegion,
    };

    let tile = [100_000, 100_000];
    let v21 = dat_v21_with_layers(&[(tile, None)], &["Ground"]);
    let v20 = single_unmarked_q16_dat_v20(v21.clone());
    let ground = ecosystem(&[("Ground", "cover.dds")]);
    let catalog = format!(
        "*BEGIN_WATERSHEETS *WATERSHEET Pond *MINX -4 *MAXX 38
         *MINY 10 *MAXY 45 *ZHEIGHT 2 {WATER_SURFACE} *END_SHEET *END_WATERSHEETS"
    );
    let fixture = |dat: &[u8]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", dat),
            ("Ground.eco", ground.as_bytes()),
            ("cover.dds", &solid_bc1(0xffff)),
            ("dust.dds", &solid_bc1(0xffff)),
            ("wind.dds", &solid_bc1(0xffff)),
            ("water.dat", catalog.as_bytes()),
        ])
    };
    let (_tmp, path20) = fixture(&v20);
    let (_tmp, path21) = fixture(&v21);
    let report20 = inspect_q16_v20_archive_terrain_53rz(&path20, "Project.zon").unwrap();
    let report21 = inspect_q16_archive_terrain_53rz(&path21, "Project.zon").unwrap();
    assert_eq!(report20.dat_version, 20);
    assert_eq!(report20.tiles_with_rectangles, 0);
    assert_eq!(report20.hole_quads, report21.hole_quads);
    assert_eq!(report20.source_xy_bounds, report21.source_xy_bounds);
    assert_eq!(
        report20.common.emitted_triangles,
        report21.common.emitted_triangles
    );
    assert_ne!(report20.common.source_id, report21.common.source_id);
    assert!(inspect_q16_archive_terrain_53rz(&path20, "Project.zon").is_err());
    assert!(inspect_q16_v20_archive_terrain_53rz(&path21, "Project.zon").is_err());

    let bake = |path: &std::path::Path, dat_version, include_water_sheets| {
        build_q16_archive_visual_preview_with_options_53rz(
            path,
            "Project.zon",
            Q16PreviewRegion {
                min: tile,
                max: tile,
            },
            17,
            Q16PreviewOptions {
                dat_version,
                include_water_sheets,
                include_named_water_sheets: true,
                ..Default::default()
            },
        )
    };
    let baked20 = bake(&path20, Q16DatVersion::V20, false).unwrap();
    let baked21 = bake(&path21, Q16DatVersion::V21, false).unwrap();
    assert_ne!(baked20.bake_revision, baked21.bake_revision);
    assert_eq!(baked20.scene.meshes.len(), 2);
    let water = baked20.stats.water_sheets.unwrap();
    let [sheet] = water.named_sheets.as_deref().unwrap() else {
        panic!("expected one named water sheet");
    };
    assert_eq!(sheet.world_min_xy, [0., 10.]);
    for (left, right) in baked20.scene.meshes.iter().zip(&baked21.scene.meshes) {
        assert_eq!(left.positions, right.positions);
        assert_eq!(left.normals, right.normals);
        assert_eq!(left.uvs, right.uvs);
        assert_eq!(left.primitives[0].indices, right.primitives[0].indices);
    }
    assert_eq!(
        baked20.scene.textures[0].png_bytes,
        baked21.scene.textures[0].png_bytes
    );
    let error = bake(&path20, Q16DatVersion::V20, true).unwrap_err();
    assert!(format!("{error:#}").contains("tiled water sheets require packed DAT v21"));
}

#[test]
fn q16_archive_reads_exact_v21_provider_and_preserves_rectangles_and_holes() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_q16_archive_terrain_53rz, prepare_explicit_q16_project_53rz,
    };
    let words = [1, 2, 3, 4];
    let bytes = dat_v21(&[([100_001, 100_000], Some(words)), ([99_999, 100_001], None)]);
    let (_tmp, path) = archive(&[
        ("Source.zon", PROJECT_Q16),
        ("Source.dat", b"wrong provider"),
        ("Custom.dat", &bytes),
    ]);
    let observed = inspect_q16_archive_terrain_53rz(&path, "source.ZON").unwrap();
    let report = &observed.common;
    assert_eq!(
        observed,
        inspect_q16_archive_terrain_53rz(&path, "Source.zon").unwrap()
    );
    assert_eq!(report.descriptor_member, "Source.zon");
    assert_eq!(report.dat_member, "Custom.dat");
    assert_eq!(report.project.version, 4);
    assert!(!report.project.version_defaulted);
    assert_eq!(report.project.quads_per_tile, 16);
    assert_eq!(report.project.tile_width, 64.0);
    assert_eq!(report.counted_tiles, 2);
    assert_eq!(report.prepared_tiles, 2);
    assert_eq!(report.emitted_triangles, 1_020);
    assert_eq!(observed.dat_version, 21);
    assert_eq!(observed.tiles_with_rectangles, 1);
    assert_eq!(observed.hole_quads, 2);
    assert_eq!(observed.authored_extents.min, [-64.0, -64.0, -200.5]);
    let bounds = observed.source_xy_bounds.unwrap();
    assert_eq!(bounds.min, [-64, 0]);
    assert_eq!(bounds.max, [128, 128]);

    let direct = prepare_explicit_q16_project_53rz(
        NamedSource {
            name: b"Source.zon",
            bytes: PROJECT_Q16,
        },
        &[provider(&bytes)],
        &SourceLimits::default(),
    )
    .unwrap();
    assert_eq!(
        direct.source.dat.tiles()[0].extension.rectangle_words,
        Some(words)
    );
    assert_eq!(direct.source.prepared[0].coordinate(), [99_999, 100_001]);
    assert_eq!(
        report.source_id,
        blake3::Hash::from_bytes(direct.source.source_id)
            .to_hex()
            .as_str()
    );
}

#[test]
fn q16_refuses_wrong_project_dat_suffix_and_extent_inputs() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_q16_archive_terrain_53rz, prepare_explicit_q16_project_53rz,
    };
    let bytes = dat_v21(&[([100_001, 100_000], None)]);
    let with_suffix = [&bytes[..], b"tail"].concat();
    let no_extents = b"EQTZP *NAME Custom *QUADSPERTILE 16 *UNITSPERVERT 4 *VERSION 4";
    let invalid_extent = [
        no_extents.as_slice(),
        b" *MIN_EXTENTS NaN 0 0 *MAX_EXTENTS 128 128 128",
    ]
    .concat();
    let reversed_extent = [
        no_extents.as_slice(),
        b" *MIN_EXTENTS 0 0 5 *MAX_EXTENTS 128 128 4",
    ]
    .concat();
    let out_of_bounds = dat_v21(&[([100_002, 100_001], None)]);
    let inexact = dat_v21(&[([200_000, 100_000], None)]);
    let wide_units = String::from_utf8(PROJECT_Q16.to_vec())
        .unwrap()
        .replace("4.0", "512");
    let v20 = dat(&[]);
    for (desc, payload, expected) in [
        (PROJECT, bytes.as_slice(), "only q16"),
        (
            b"EQTZP *NAME Custom *QUADSPERTILE 16 *UNITSPERVERT 4".as_slice(),
            &bytes,
            "version 4",
        ),
        (PROJECT_Q16, v20.as_slice(), "version 20"),
        (PROJECT_Q16, &with_suffix, "DAT suffix"),
        (no_extents.as_slice(), &bytes, "missing *MIN_EXTENTS"),
        (&invalid_extent, &bytes, "finite"),
        (&reversed_extent, &bytes, "minimum"),
        (PROJECT_Q16, &out_of_bounds, "outside the authored"),
        (wide_units.as_bytes(), &inexact, "exact binary32"),
    ] {
        let result = prepare_explicit_q16_project_53rz(
            descriptor(desc),
            &[provider(payload)],
            &SourceLimits::default(),
        );
        let error = result.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
    let (_tmp, path) = archive(&[("Entry.zon", PROJECT_Q16), ("custom.dat", &bytes)]);
    assert!(format!(
        "{:#}",
        inspect_q16_archive_terrain_53rz(&path, "Entry.zon").unwrap_err()
    )
    .contains("exact spelling"));
}

#[test]
fn q16_checks_full_horizontal_span_and_reports_empty_bounds() {
    use eqoxide_asset_server::eqg::terrain_source::prepare_explicit_q16_project_53rz;
    let desc = b"EQTZP *NAME Custom *QUADSPERTILE 16 *UNITSPERVERT 32 *VERSION 4
        *MIN_EXTENTS -16777216 -16777216 -128 *MAX_EXTENTS 16777216 16777216 128";
    let bytes = dat_v21(&[([70_000, 100_000], None), ([130_000, 100_000], None)]);
    let limits = SourceLimits::default();
    let error = prepare_explicit_q16_project_53rz(descriptor(desc), &[provider(&bytes)], &limits)
        .unwrap_err()
        .to_string();
    assert!(error.contains("exact binary32"), "{error}");
    let empty = dat_v21(&[]);
    let observed =
        prepare_explicit_q16_project_53rz(descriptor(desc), &[provider(&empty)], &limits).unwrap();
    assert!(observed.source.prepared.is_empty());
    assert_eq!(observed.source_xy_bounds, None);
}

const TEXTURE_LAYER: &str = "*LAYER {name}
*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10
*MINSLOPE 0 *MAXSLOPE 120 *SLOPETOL 8
*COVERMAP {cover} *DETAILMAP dust.dds *NORMALMAP wind.dds
*DETAILREPEAT 6 *NORMALREPEAT 12
*BLENDMAP default.bmp *LAYERINGMAP default.bmp
*END_LAYER";

fn ecosystem(layers: &[(&str, &str)]) -> String {
    let mut text = String::from("*TEXTUREPART\n");
    for (label, cover) in layers {
        text.push_str(
            &TEXTURE_LAYER
                .replace("{name}", label)
                .replace("{cover}", cover),
        );
        text.push('\n');
    }
    text.push_str("*END_TEXTUREPART\n");
    text
}

#[test]
fn packed_v20_profiles_bind_the_same_material_sources_as_q16_v21() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_archive_materials_53rz, inspect_q16_archive_materials_53rz,
        inspect_q16_v20_archive_materials_53rz,
    };

    let tile = [100_000, 100_000];
    let q16_v21 = dat_v21_with_layers(&[(tile, None)], &["ZBase", "Overlay"]);
    let q16_v20 = single_unmarked_q16_dat_v20(q16_v21.clone());
    let mut q32_v20 = dat(&[(tile, 12., 0)]);
    // A packed v20 tile ends with the layer count followed by four section
    // counts when it has no material layers or placements.
    let layer_count = q32_v20.len() - 5 * 4;
    q32_v20.splice(
        layer_count..layer_count + 4,
        b"\x02\0\0\0ZBase\0Overlay\0\x02\0\0\0\0\x40\x80\xff"
            .iter()
            .copied(),
    );
    let mut base = ecosystem(&[("Sand", "Cover.DDS")]);
    base.push_str(
        "*OBJECTPART *LAYER rocks *OBJECT pebble \
         *RELATIONSHIP canopy *MINDISTANCE 0 *MAXDISTANCE 2 *END_RELATIONSHIP \
         *END_LAYER *END_OBJECTPART",
    );
    let overlay = ecosystem(&[("Dust", "Ridge.dds")]);
    let pack = |project: &[u8], dat: &[u8]| {
        archive(&[
            ("Entry.zon", project),
            ("Custom.dat", dat),
            ("ZBase.eco", base.as_bytes()),
            ("Overlay.eco", overlay.as_bytes()),
            ("cover.dds", b"cover"),
            ("Ridge.dds", b"ridge"),
            ("dust.dds", b"detail"),
            ("wind.dds", b"normal"),
        ])
    };
    let (_q32_dir, q32) = pack(PROJECT, &q32_v20);
    let (_q16_v20_dir, q16_v20) = pack(PROJECT_Q16, &q16_v20);
    let (_q16_v21_dir, q16_v21) = pack(PROJECT_Q16, &q16_v21);
    let q32_report = inspect_archive_materials_53rz(&q32, "Entry.zon").unwrap();
    let q16_v20_report = inspect_q16_v20_archive_materials_53rz(&q16_v20, "Entry.zon").unwrap();
    let q16_v21_report = inspect_q16_archive_materials_53rz(&q16_v21, "Entry.zon").unwrap();
    assert_eq!(q32_report.schema, "eqg-terrain-q32-v20-material-sources-v1");
    assert_eq!(
        q16_v20_report.schema,
        "eqg-terrain-q16-v20-material-sources-v1"
    );
    assert_eq!(q16_v20_report.terrain.dat_version, 20);
    assert_eq!(q32_report.terrain.counted_tiles, 1);
    assert_eq!(
        q32_report.materials.tiles[0].layers[1].coverage_resolution,
        Some(2)
    );
    let expected = serde_json::to_value(q16_v21_report.materials).unwrap();
    assert_eq!(
        serde_json::to_value(q32_report.materials).unwrap(),
        expected
    );
    assert_eq!(
        serde_json::to_value(q16_v20_report.materials).unwrap(),
        expected
    );
    assert!(inspect_q16_v20_archive_materials_53rz(&q16_v21, "Entry.zon").is_err());
}

#[test]
fn q32_v21_terrain_paths_consume_the_extension_and_reuse_v20_geometry() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            bake_q32_archive_terrain_collision_53rz, bake_q32_v21_archive_scene_package_53rz,
            bake_q32_v21_archive_terrain_collision_53rz, build_q32_archive_visual_preview_53rz,
            build_q32_v21_archive_terrain_preview_53rz, inspect_archive_terrain_53rz,
            inspect_q32_v21_archive_terrain_53rz, Q32PreviewOptions, TerrainPreviewRegion,
            TerrainPreviewSelection,
        },
        static_collision::CollisionGeometryProfile,
    };

    let project = b"EQTZP *NAME Custom *QUADSPERTILE 32 *UNITSPERVERT 5 *VERSION 4
        *MIN_EXTENTS 0 0 -10 *MAX_EXTENTS 160 160 30";
    let tile = [100_000, 100_000];
    let mut v20 = dat(&[(tile, 2., 0)]);
    let flags = 12 + b"independent-header\0".len() + 4 + 12 + 3 * 1089 * 4;
    v20[flags + 33] = 1;
    let layer_count = v20.len() - 5 * 4;
    v20.splice(
        layer_count..layer_count + 4,
        b"\x01\0\0\0Ground\0".iter().copied(),
    );
    v20.truncate(v20.len() - 4 * 4);
    v20.extend(2u32.to_le_bytes());
    for offset_x in [5.0f32, 15.0] {
        v20.extend(b"Ledger\0\0");
        v20.extend(100_000u32.to_le_bytes());
        v20.extend(100_000u32.to_le_bytes());
        for value in [offset_x, 5., 2., 0., 0., 0., 1., 1., 1.] {
            v20.extend(value.to_le_bytes());
        }
        v20.push(0);
    }
    v20.extend([0; 3 * 4]);
    let mut v21 = v20.clone();
    v21[..4].copy_from_slice(&21u32.to_le_bytes());
    let mut extension = 91u32.to_le_bytes().to_vec();
    extension.push(128);
    for value in [0.0f32, 0., 5., 5.] {
        extension.extend(value.to_le_bytes());
    }
    let extension_start = flags + 1024 + 4;
    v21.splice(extension_start..extension_start, extension);
    v21.truncate(v21.len() - 4);
    v21.extend(1u32.to_le_bytes());
    v21.extend(b"Scene\0");
    for coordinate in tile {
        v21.extend((coordinate as u32).to_le_bytes());
    }
    for value in [10.0f32, 5., 2., 0., 0., 90., 1., 1., 1., 0.] {
        v21.extend(value.to_le_bytes());
    }
    let eco = ecosystem(&[("Ground", "cover.dds")]);
    let cover = solid_bc1(0xffff);
    let model = authored_preview_cutout();
    let group = b"*BEGIN_OBJECTGROUP
        *BEGIN_OBJECT *NAME Ledger *POSITION 2 3 4 *ROTATION 0 0 0 *SCALE 2
        *END_OBJECT *END_OBJECTGROUP";
    let pack = |descriptor: &[u8], bytes: &[u8]| {
        archive(&[
            ("Entry.zon", descriptor),
            ("Custom.dat", bytes),
            ("Ground.eco", eco.as_bytes()),
            ("cover.dds", &cover),
            ("dust.dds", &cover),
            ("wind.dds", b"bound terrain normal"),
            ("Ledger.mod", &model),
            ("Scene.tog", group),
            ("paint.dds", &cover),
        ])
    };
    let (_temp_v20, old) = pack(project, &v20);
    let (temp, new) = pack(project, &v21);
    let inspect = inspect_q32_v21_archive_terrain_53rz;
    let old_report = inspect_archive_terrain_53rz(&old, "Entry.zon").unwrap();
    let report = inspect(&new, "Entry.zon").unwrap();
    assert_eq!(report.schema, "eqg-terrain-q32-v21-archive-inspection-v1");
    assert_eq!(report.counted_tiles, 1);
    assert_eq!(report.emitted_triangles, old_report.emitted_triangles);
    assert_ne!(report.source_id, old_report.source_id);
    assert!(inspect(&old, "Entry.zon").is_err());
    assert!(inspect_archive_terrain_53rz(&new, "Entry.zon").is_err());
    let (_temp, invalid_project) = pack(PROJECT, &v21);
    assert!(inspect(&invalid_project, "Entry.zon").is_err());

    let bounds = TerrainPreviewRegion {
        min: tile,
        max: tile,
    };
    let old_visual = build_q32_archive_visual_preview_53rz(
        &old,
        "Entry.zon",
        TerrainPreviewSelection::Region(bounds),
        33,
        Default::default(),
    )
    .unwrap();
    let visual = build_q32_v21_archive_terrain_preview_53rz(
        &new,
        "Entry.zon",
        bounds,
        33,
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        visual.scene.meshes[0].positions,
        old_visual.scene.meshes[0].positions
    );
    assert_eq!(
        visual.scene.meshes[0].primitives[0].indices,
        old_visual.scene.meshes[0].primitives[0].indices
    );
    assert_ne!(visual.bake_revision, old_visual.bake_revision);

    let old_collision = temp.path().join("v20.glb");
    let collision = temp.path().join("v21.glb");
    let profile = CollisionGeometryProfile::LocalTriangles;
    let old = bake_q32_archive_terrain_collision_53rz(&old, "Entry.zon", &old_collision, profile)
        .unwrap();
    let report =
        bake_q32_v21_archive_terrain_collision_53rz(&new, "Entry.zon", &collision, profile)
            .unwrap();
    assert_eq!(report.schema, "eqg-terrain-q32-v21-collision-inspection-v1");
    assert_eq!(report.collision_triangles, 2046);
    assert_eq!(report.collision_triangles, old.collision_triangles);
    assert_ne!(report.bake_revision, old.bake_revision);
    let (_, output_buffers, _) = gltf::import(&collision).unwrap();
    let (_, control_buffers, _) = gltf::import(&old_collision).unwrap();
    assert_eq!(output_buffers[0].0, control_buffers[0].0);

    let store = temp.path().join("offline");
    let package = bake_q32_v21_archive_scene_package_53rz(
        &new,
        "Entry.zon",
        "authored",
        33,
        Q32PreviewOptions {
            include_direct_models: true,
            include_object_groups: true,
            ..Default::default()
        },
        &store,
    )
    .unwrap();
    assert_bound_package(&store, &package);
    assert_eq!(package.visual.emitted_tiles, 1);
    let direct = package.visual.direct_models.unwrap();
    assert_eq!((direct.models, direct.instances), (1, 2));
    let group = package.visual.object_groups.unwrap();
    assert_eq!(
        (group.placements, group.instances, group.new_meshes),
        (1, 1, 0)
    );
    assert_eq!(
        package.collision.collision_triangles,
        report.collision_triangles
    );
    assert_eq!(package.collision.direct_models.unwrap().instances, 2);
    let group_collision = package.collision.object_groups.unwrap();
    assert_eq!(
        (group_collision.groups, group_collision.children.instances),
        (1, 1)
    );
}

#[test]
fn q32_preview_bakes_authored_height_axes_and_keeps_a_hole_open() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q32_archive_visual_preview_53rz, TerrainPreviewRegion, TerrainPreviewSelection,
        TerrainTextureOptions,
    };

    let coordinate = [100_001, 99_998];
    let mut raw = dat(&[(coordinate, 12., 0)]);
    let height = |x: usize, y: usize| (2 * x + y) as f32 + if (x, y) == (5, 8) { 11. } else { 0. };
    let grid = 12 + b"independent-header\0".len() + 4 + 12;
    for y in 0..33 {
        for x in 0..33 {
            let offset = grid + (y * 33 + x) * 4;
            raw[offset..offset + 4].copy_from_slice(&height(x, y).to_le_bytes());
        }
    }
    let hole = [7, 11];
    raw[grid + 3 * 33 * 33 * 4 + hole[1] * 32 + hole[0]] = 1;
    let layer_count = raw.len() - 5 * 4;
    raw.splice(
        layer_count..layer_count + 4,
        b"\x01\0\0\0Ground\0".iter().copied(),
    );
    let ground = ecosystem(&[("Ground", "red.dds")]);
    let (_tmp, path) = archive(&[
        ("Entry.zon", PROJECT),
        ("Custom.dat", &raw),
        ("Ground.eco", ground.as_bytes()),
        ("red.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"unused"),
    ]);
    let region = TerrainPreviewRegion {
        min: coordinate,
        max: coordinate,
    };
    let build = |selection| {
        build_q32_archive_visual_preview_53rz(
            &path,
            "Entry.zon",
            selection,
            65,
            TerrainTextureOptions::default(),
        )
        .unwrap()
    };
    let preview = build(TerrainPreviewSelection::Region(region));
    assert_eq!(
        preview.bake_revision,
        build(TerrainPreviewSelection::WholeProject).bake_revision
    );
    let mesh = &preview.scene.meshes[0];
    assert_eq!(mesh.positions.len(), 33 * 33);
    for (i, &position) in mesh.positions.iter().enumerate() {
        let (x, y) = (i % 33, i / 33);
        assert_eq!(
            position,
            [160. + x as f32 * 5., -320. + y as f32 * 5., height(x, y)]
        );
    }
    assert_eq!(mesh.uvs[0], [0.5 / 65.; 2]);
    assert_eq!(mesh.uvs[33 * 33 - 1], [64.5 / 65.; 2]);
    let indices = &mesh.primitives[0].indices;
    assert_eq!(preview.stats.emitted_triangles, indices.len() / 3);
    assert_eq!(preview.stats.padded_texels, 1);
    assert!(preview.stats.emitted_triangles > 2);
    let image = image::load_from_memory(&preview.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgb8();
    assert!(image.pixels().all(|p| p.0 == [255, 0, 0]));
}

#[test]
fn q32_whole_preview_preserves_tile_bindings_across_the_batch_boundary() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q32_archive_visual_preview_53rz, build_q32_archive_whole_visual_preview_53rz,
            Q16NormalMapY, Q32PreviewOptions, TerrainPreviewRegion, TerrainPreviewSelection,
            TerrainTextureOptions,
        },
        static_scene::{write_bounded_static_visual_with_pbr_bindings, StaticPbrBindings},
    };

    let header = 12 + b"independent-header\0".len() + 4;
    let mut project = dat(&[])[..header].to_vec();
    project[header - 4..header].copy_from_slice(&129u32.to_le_bytes());
    for x in 100_000..100_129 {
        let mut tile = dat(&[([x, 100_000], 5., 0)]);
        let layer_count = tile.len() - 5 * 4;
        tile.splice(
            layer_count..layer_count + 4,
            b"\x01\0\0\0Ground\0".iter().copied(),
        );
        project.extend(&tile[header..]);
    }
    let ground = ecosystem(&[("Ground", "red.dds")]);
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT),
        ("Custom.dat", &project),
        ("Ground.eco", ground.as_bytes()),
        ("red.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", &rgba32_dds(1, 1, &[[128, 128, 255, 255]])),
    ]);
    let textures = TerrainTextureOptions {
        normal_map_y: Some(Q16NormalMapY::IncreasingV),
        ..Default::default()
    };
    let preview = build_q32_archive_whole_visual_preview_53rz(
        &path,
        "Project.zon",
        17,
        Q32PreviewOptions {
            textures,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(preview.stats.terrain_batches.len(), 2);
    assert_eq!(preview.stats.emitted_tiles, 129);
    assert_eq!(preview.scene.instances.len(), 129);
    assert_eq!(preview.scene.textures.len(), 258);
    assert_eq!(preview.normal_textures.len(), 129);

    for x in [100_064, 100_065] {
        let tile = [x, 100_000];
        let regional = build_q32_archive_visual_preview_53rz(
            &path,
            "Project.zon",
            TerrainPreviewSelection::Region(TerrainPreviewRegion {
                min: tile,
                max: tile,
            }),
            17,
            textures,
        )
        .unwrap();
        let mesh_index = preview
            .scene
            .meshes
            .iter()
            .position(|mesh| mesh.name == regional.scene.meshes[0].name)
            .unwrap();
        assert_eq!(preview.scene.instances[mesh_index].mesh_index, mesh_index);
        let mesh = &preview.scene.meshes[mesh_index];
        assert_eq!(mesh.normals, regional.scene.meshes[0].normals);
        let material_index = mesh.primitives[0].material_index;
        let color = preview.scene.materials[material_index]
            .texture_index
            .unwrap();
        let normal = preview.normal_textures[&material_index].texture_index;
        assert_eq!(
            preview.scene.textures[color].png_bytes,
            regional.scene.textures[0].png_bytes
        );
        assert_eq!(
            preview.scene.textures[normal].png_bytes,
            regional.scene.textures[1].png_bytes
        );
    }

    let output = tmp.path().join("existing.glb");
    std::fs::write(&output, b"existing").unwrap();
    let error = write_bounded_static_visual_with_pbr_bindings(
        &preview.scene,
        &preview.material_policy,
        preview.material_profile,
        StaticPbrBindings {
            emission: &Default::default(),
            normal_textures: &preview.normal_textures,
        },
        &preview.bake_revision,
        &output,
        1,
    )
    .unwrap_err();
    assert!(error.to_string().contains("output byte limit"));
    assert_eq!(std::fs::read(&output).unwrap(), b"existing");
}

#[test]
fn q32_visual_preview_uses_direct_anchors_and_shares_placed_models() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q32_archive_visual_preview_with_options_53rz, Q32PreviewOptions,
        TerrainPreviewSelection,
    };

    let mut raw = dat(&[([100_000, 100_000], 5., 0)]);
    let layer_count = raw.len() - 5 * 4;
    raw.truncate(layer_count);
    raw.extend(b"\x01\0\0\0Ground\0");
    raw.extend(2u32.to_le_bytes());
    for (name, offset_x) in [("Ledger", 2.0_f32), ("LEDGER", 4.0_f32)] {
        raw.extend(name.bytes());
        raw.extend(b"\0variant\0");
        raw.extend(100_001_i32.to_le_bytes());
        raw.extend(99_998_i32.to_le_bytes());
        for value in [offset_x, 3., 4., 0., 0., 0., 2., 2., 2.] {
            raw.extend(value.to_le_bytes());
        }
        raw.push(0);
    }
    raw.extend([0; 3 * 4]);
    let ground = ecosystem(&[("Ground", "red.dds")]);
    let model = authored_preview_cutout();
    let (_tmp, path) = archive(&[
        ("Project.zon", PROJECT),
        ("Custom.dat", &raw),
        ("Ground.eco", ground.as_bytes()),
        ("red.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"unused"),
        ("Ledger.MOD", &model),
        ("PAINT.DDS", &rgba32_dds(1, 1, &[[69, 123, 201, 173]])),
    ]);
    let bake = |include_direct_models| {
        build_q32_archive_visual_preview_with_options_53rz(
            &path,
            "Project.zon",
            TerrainPreviewSelection::WholeProject,
            33,
            Q32PreviewOptions {
                include_direct_models,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let terrain = bake(false);
    let preview = bake(true);
    assert_eq!(terrain.scene.meshes.len(), 1);
    assert_ne!(terrain.bake_revision, preview.bake_revision);
    assert_eq!(preview.stats.emitted_tiles, 1);
    assert_eq!(preview.scene.meshes.len(), 2);
    let stats = preview.stats.direct_models.unwrap();
    assert_eq!((stats.models, stats.instances), (1, 2));
    let direct = &preview.scene.instances[1..];
    assert_eq!(direct.len(), 2);
    assert!(direct.iter().all(|instance| instance.mesh_index == 1));
    assert_eq!(direct[0].matrix[3], [162., -317., 4., 1.]);
    assert_eq!(direct[1].matrix[3], [164., -317., 4., 1.]);
}

#[test]
fn q32_package_binds_both_components_from_the_same_bake() {
    use eqoxide_asset_server::{
        eqg::terrain_source::bake_q32_archive_scene_package_53rz, manifest::ManifestStore,
    };

    let mut raw = dat(&[([100_002, 99_998], 5., 0)]);
    let layer_count = raw.len() - 5 * 4;
    raw.splice(
        layer_count..layer_count + 4,
        b"\x01\0\0\0Ground\0".iter().copied(),
    );
    let ground = ecosystem(&[("Ground", "red.dds")]);
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT),
        ("Custom.dat", &raw),
        ("Ground.eco", ground.as_bytes()),
        ("red.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"unused"),
    ]);
    let store = tmp.path().join("offline");
    let bake = |side| {
        bake_q32_archive_scene_package_53rz(
            &path,
            "Project.zon",
            "authored",
            side,
            Default::default(),
            &store,
        )
    };
    let report = bake(17).unwrap();
    assert_eq!(
        (
            report.visual.emitted_tiles,
            report.collision.collision_tiles
        ),
        (1, 1)
    );
    assert_bound_package(&store, &report);
    let manifests = ManifestStore::new(&store);
    assert!(bake(16).is_err());
    assert_eq!(
        manifests.load_latest("zone/authored").unwrap().revision,
        report.manifest_revision
    );
}

fn assert_bound_package<T>(
    store: &std::path::Path,
    report: &eqoxide_asset_server::eqg::terrain_source::TerrainScenePackageReport<T>,
) {
    use eqoxide_asset_server::{
        cas::Cas,
        manifest::ManifestStore,
        static_collision::LOCAL_TRIANGLES_CAPABILITY,
        static_scene_descriptor::{bind_scene_descriptor_to_manifest, DescriptorLimits},
    };

    let manifests = ManifestStore::new(store);
    let manifest = manifests
        .load("zone/authored", &report.manifest_revision)
        .unwrap();
    assert_eq!(manifest.files.len(), 3);
    assert!(manifest
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == LOCAL_TRIANGLES_CAPABILITY));
    let cas = Cas::new(store);
    let assemble = |path: &str| {
        let file = manifest
            .files
            .iter()
            .find(|file| file.path == path)
            .unwrap();
        let bytes: Vec<_> = file
            .chunks
            .iter()
            .flat_map(|hash| {
                let chunk = cas.get(hash).unwrap();
                assert_eq!(Cas::hash(&chunk), *hash);
                chunk
            })
            .collect();
        assert_eq!(bytes.len() as u64, file.size);
        assert_eq!(Cas::hash(&bytes), file.blake3);
        bytes
    };
    let scene = assemble("scene.json");
    let bound = bind_scene_descriptor_to_manifest(
        &scene,
        &manifest,
        "authored",
        &DescriptorLimits::default(),
    )
    .unwrap();
    assert_eq!(bound.manifest_revision(), report.manifest_revision);
    for component in ["visual.glb", "collision.glb"] {
        let glb = assemble(component);
        let length = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let header: serde_json::Value = serde_json::from_slice(&glb[20..20 + length]).unwrap();
        assert_eq!(
            header["extras"]["eqoxideAsset"]["bakeRevision"],
            report.bake_revision
        );
    }
}

#[test]
fn q16_packages_share_the_manifest_contract_and_keep_water_visual_only() {
    use eqoxide_asset_server::eqg::terrain_source::{
        bake_q16_archive_partitioned_scene_package_53rz, bake_q16_archive_scene_package_53rz,
        Q16DatVersion, Q16PreviewOptions,
    };

    let tile = [100_000, 100_000];
    let v21 = dat_v21_with_layers(&[(tile, None)], &["Ground"]);
    let v20 = single_unmarked_q16_dat_v20(v21.clone());
    let ground = ecosystem(&[("Ground", "cover.dds")]);
    let catalog = format!(
        "*BEGIN_WATERSHEETS *WATERSHEET Pond *MINX -4 *MAXX 38
         *MINY 10 *MAXY 45 *ZHEIGHT 2 {WATER_SURFACE} *END_SHEET *END_WATERSHEETS"
    );
    for (bytes, dat_version) in [(v20, Q16DatVersion::V20), (v21, Q16DatVersion::V21)] {
        let (tmp, path) = archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &bytes),
            ("Ground.eco", ground.as_bytes()),
            ("cover.dds", &solid_bc1(0xffff)),
            ("dust.dds", &solid_bc1(0xffff)),
            ("wind.dds", &solid_bc1(0xffff)),
            ("water.dat", catalog.as_bytes()),
        ]);
        let store = tmp.path().join("offline");
        let bake = |include_named_water_sheets| {
            bake_q16_archive_scene_package_53rz(
                &path,
                "Project.zon",
                "authored",
                17,
                Q16PreviewOptions {
                    dat_version,
                    include_named_water_sheets,
                    ..Default::default()
                },
                &store,
            )
            .unwrap()
        };
        let plain = bake(false);
        let wet = bake(true);
        assert_bound_package(&store, &wet);
        let water = wet.visual.water_sheets.as_ref().unwrap();
        assert_eq!((water.sheets, water.triangles), (1, 2));
        assert_ne!(wet.bake_revision, plain.bake_revision);
        assert_eq!(wet.collision.collision_tiles, 1);
        assert_eq!(
            wet.collision.collision_triangles,
            plain.collision.collision_triangles
        );
        let partitioned = bake_q16_archive_partitioned_scene_package_53rz(
            &path,
            "Project.zon",
            "authored",
            17,
            Q16PreviewOptions {
                dat_version,
                include_named_water_sheets: true,
                ..Default::default()
            },
            &store,
        )
        .unwrap();
        assert_bound_package(&store, &partitioned);
        assert_ne!(partitioned.bake_revision, wet.bake_revision);
        assert_eq!(partitioned.visual.terrain_batches.len(), 1);
        assert_eq!(partitioned.visual.water_sheets.unwrap().sheets, 1);
    }
}

#[test]
fn q16_material_sources_bind_explicit_members_in_dat_and_eco_order() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_materials_53rz;

    let dat = dat_v21_with_layers(
        &[([100_000, 100_000], None), ([100_001, 100_000], None)],
        &["ZBase", "AOverlay"],
    );
    let base = ecosystem(&[("Sand", "Cover.DDS"), ("Clay", "Ridge.dds")]);
    let overlay = ecosystem(&[("Dust", "Ridge.dds")]);
    let (_tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("zbase.ECO", base.as_bytes()),
        ("AOverlay.eco", overlay.as_bytes()),
        ("ZBase.dds", b"decoy"),
        ("Sand.dds", b"decoy"),
        ("unreferenced.eco", b"bad syntax"),
        ("cover.dds", b"cover"),
        ("Ridge.dds", b"ridge"),
        ("dust.dds", b"detail"),
        ("wind.dds", b"normal"),
    ]);

    let report = inspect_q16_archive_materials_53rz(&path, "Project.zon").unwrap();
    assert_eq!(report.schema, "eqg-terrain-q16-v21-material-sources-v1");
    assert_eq!(report.terrain.common.counted_tiles, 2);
    assert_eq!(report.materials.ecosystems.len(), 2);
    assert_eq!(report.materials.ecosystems[0].member, "zbase.ECO");
    assert_eq!(report.materials.ecosystems[1].member, "AOverlay.eco");
    let layers = &report.materials.ecosystems[0].texture_layers;
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].name, "Sand");
    assert_eq!(layers[0].cover_member, "cover.dds");
    assert_eq!(layers[0].detail_member, "dust.dds");
    assert_eq!(layers[0].normal_member, "wind.dds");
    assert_eq!(layers[0].detail_repeat, 6);
    assert_eq!(layers[0].normal_repeat, 12);
    assert_eq!(layers[0].height.minimum, -80.0);
    assert_eq!(layers[0].slope.maximum, 120.0);
    assert_eq!(layers[0].slope.tolerance, 8.0);
    assert_eq!(layers[1].name, "Clay");
    assert_eq!(layers[1].cover_member, "Ridge.dds");
    for tile in &report.materials.tiles {
        assert_eq!(tile.layers[0].ecosystem, 0);
        assert_eq!(tile.layers[0].coverage_resolution, None);
        assert_eq!(tile.layers[1].ecosystem, 1);
        assert_eq!(tile.layers[1].coverage_resolution, Some(2));
    }
}

fn rgba32_dds(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    assert_eq!(pixels.len() as u32, width * height);
    let mut dds = vec![0; 128];
    dds[..4].copy_from_slice(b"DDS ");
    for (offset, word) in [
        (4, 124u32),
        (8, 0x100f),
        (12, height),
        (16, width),
        (20, 4 * width),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 0xff0000),
        (96, 0xff00),
        (100, 0xff),
        (104, 0xff000000),
        (108, 0x1000),
    ] {
        dds[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
    for &[r, g, b, a] in pixels {
        dds.extend_from_slice(&[b, g, r, a]);
    }
    dds
}

#[test]
fn q16_normal_source_inspection_decodes_each_bound_dds_once() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_q16_archive_materials_53rz, inspect_q16_archive_normal_sources_53rz,
    };

    let dds = rgba32_dds(
        2,
        2,
        &[
            [128, 128, 255, 255],
            [255, 255, 64, 128],
            [44, 147, 127, 128],
            [0, 16, 128, 128],
        ],
    );
    let dat = dat_v21_with_layers(&[([100_000, 100_000], None)], &["Ground", "Overlay"]);
    let eco = ecosystem(&[("Sand", "cover.dds")]);
    let fixture = |normal: &[u8]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat),
            ("Ground.eco", eco.as_bytes()),
            ("Overlay.eco", eco.as_bytes()),
            ("cover.dds", b"bound cover"),
            ("dust.dds", b"bound detail"),
            ("Wind.DDS", normal),
            ("unused.dds", b"unbound"),
        ])
    };
    let (_tmp, path) = fixture(&dds);
    let report = inspect_q16_archive_normal_sources_53rz(&path, "Project.zon").unwrap();
    assert_eq!(report.normal_sources.len(), 1);
    assert_eq!(report.materials.ecosystems.len(), 2);
    let source = &report.normal_sources[0];
    assert_eq!(source.member, "Wind.DDS");
    assert_eq!(source.dds_format, "32-bit");
    assert_eq!(source.dimensions, [2, 2]);
    assert_eq!(source.rgba_min, [0, 16, 64, 128]);
    assert_eq!(source.rgba_max, [255; 4]);
    assert_eq!(source.blue_below_midpoint_samples, 2);
    assert_eq!(source.rg_outside_unit_disk_samples, 2);
    assert_eq!(source.ag_outside_unit_disk_samples, 2);

    let (_tmp, path) = fixture(b"DDS ");
    assert!(inspect_q16_archive_materials_53rz(&path, "Project.zon").is_ok());
    let error = inspect_q16_archive_normal_sources_53rz(&path, "Project.zon").unwrap_err();
    assert!(format!("{error:#}").contains("truncated DDS header"));
}

fn solid_bc1(color: u16) -> [u8; 136] {
    let mut bytes = [0; 136];
    bytes[..4].copy_from_slice(b"DDS ");
    for (offset, value) in [
        (4, 124u32),
        (8, 0x81007),
        (12, 4),
        (16, 4),
        (20, 8),
        (76, 32),
        (80, 4),
        (84, u32::from_le_bytes(*b"DXT1")),
        (108, 0x1000),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[128..130].copy_from_slice(&color.to_le_bytes());
    bytes
}

#[test]
fn q16_preview_composes_rgb_normals_with_repeat_coverage_and_glb_orientation() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q16_archive_visual_preview_with_options_53rz, Q16NormalMapY, Q16PreviewOptions,
            Q16PreviewRegion,
        },
        static_scene::{
            write_static_visual_with_pbr_bindings, StaticMaterialProfile, StaticPbrBindings,
        },
    };

    let min = [100_000, 100_000];
    let max = [100_001, 100_000];
    let dat = dat_v21_with_layers(&[(min, None), (max, None)], &["Ground", "Overlay"]);
    let ground =
        ecosystem(&[("Ground", "cover.dds")]).replace("*NORMALREPEAT 12", "*NORMALREPEAT 2");
    let overlay = ecosystem(&[("Overlay", "cover.dds")]).replace("wind.dds", "grass.dds");
    let normal = rgba32_dds(2, 1, &[[32, 128, 230, 0], [224, 128, 230, 255]]);
    let overlay_normal = |blue| rgba32_dds(1, 1, &[[128, 204, blue, 55]]);
    let fixture = |blue| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat),
            ("Ground.eco", ground.as_bytes()),
            ("Overlay.eco", overlay.as_bytes()),
            ("cover.dds", &solid_bc1(0xffff)),
            ("dust.dds", &solid_bc1(0xffff)),
            ("wind.dds", &normal),
            ("grass.dds", &overlay_normal(blue)),
        ])
    };
    let bake = |path: &std::path::Path, normal_map_y| {
        build_q16_archive_visual_preview_with_options_53rz(
            path,
            "Project.zon",
            Q16PreviewRegion { min, max },
            33,
            Q16PreviewOptions {
                normal_map_y,
                ..Default::default()
            },
        )
    };
    let (tmp, path) = fixture(230);
    let plain = bake(&path, None).unwrap();
    let upward = bake(&path, Some(Q16NormalMapY::DecreasingV)).unwrap();
    let downward = bake(&path, Some(Q16NormalMapY::IncreasingV)).unwrap();
    assert!(plain.normal_textures.is_empty());
    assert_ne!(plain.bake_revision, upward.bake_revision);
    assert_ne!(upward.bake_revision, downward.bake_revision);
    for (index, material) in upward.scene.materials.iter().enumerate() {
        let color = material.texture_index.unwrap();
        let normal = upward.normal_textures[&index].texture_index;
        assert_eq!([color, normal], [2 * index, 2 * index + 1]);
        assert_eq!(
            upward.scene.textures[color].png_bytes,
            plain.scene.textures[index].png_bytes
        );
    }
    let pixels = |preview: &eqoxide_asset_server::eqg::terrain_source::Q16TerrainVisualPreview| {
        image::load_from_memory(&preview.scene.textures[1].png_bytes)
            .unwrap()
            .into_rgb8()
    };
    let up = pixels(&upward);
    let down = pixels(&downward);
    assert_eq!(up.get_pixel(0, 0).0, [128, 128, 255]);
    assert_eq!(up.get_pixel(32, 32).0, [128, 204, 230]);
    assert_eq!(down.get_pixel(32, 32).0, [128, 51, 230]);
    let shared = build_q16_archive_visual_preview_with_options_53rz(
        &path,
        "Project.zon",
        Q16PreviewRegion { min, max },
        33,
        Q16PreviewOptions {
            normal_map_y: Some(Q16NormalMapY::IncreasingV),
            shared_tile_textures: true,
            ..Default::default()
        },
    );
    assert!(shared
        .unwrap_err()
        .to_string()
        .contains("shared terrain normal texels disagree"));
    let grouped = build_q16_archive_visual_preview_with_options_53rz(
        &path,
        "Project.zon",
        Q16PreviewRegion { min, max },
        33,
        Q16PreviewOptions {
            normal_map_y: Some(Q16NormalMapY::IncreasingV),
            group_tile_textures: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(grouped.stats.texture_groups.len(), 2);
    assert_eq!(grouped.scene.textures.len(), downward.scene.textures.len());
    for (grouped, separate) in grouped.scene.textures.iter().zip(&downward.scene.textures) {
        assert_eq!(grouped.png_bytes, separate.png_bytes);
    }
    // At x = 4 and 12, normal repeat 2 hits opposite texel centers.
    // The partial DAT mask takes 8/255 and 24/255 of the overlay there.
    assert_eq!(up.get_pixel(4, 0).0, [42, 130, 222]);
    assert_eq!(up.get_pixel(12, 0).0, [210, 135, 224]);

    let file = tmp.path().join("normal.glb");
    let report = write_static_visual_with_pbr_bindings(
        &downward.scene,
        &Default::default(),
        StaticMaterialProfile::ScalarPbrV1,
        StaticPbrBindings {
            emission: &Default::default(),
            normal_textures: &downward.normal_textures,
        },
        &downward.bake_revision,
        &file,
    )
    .unwrap();
    assert!(report
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == "pbr-normal-texture-v1"));
    let (doc, buffers, images) = gltf::import(&file).unwrap();
    for (index, material) in doc.materials().enumerate() {
        let binding = material.normal_texture().unwrap();
        assert_eq!(binding.texture().index(), 2 * index + 1);
        assert_eq!(binding.tex_coord(), 0);
        assert_eq!(binding.scale(), 1.);
        let image = &images[binding.texture().source().index()];
        assert_eq!([image.width, image.height], [33, 33]);
    }
    let primitive = doc.meshes().next().unwrap().primitives().next().unwrap();
    let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
    let positions: Vec<_> = reader.read_positions().unwrap().collect();
    let uv: Vec<_> = reader.read_tex_coords(0).unwrap().into_f32().collect();
    let first = 11 * 17 + 2;
    let along_source_y = 13 * 17 + 2;
    // Source +Y becomes glTF -Z and points along increasing V. A source
    // normal tilted that way encodes negative glTF tangent-space Y.
    assert_eq!(positions[first], [8., 5., -44.]);
    assert_eq!(positions[along_source_y], [8., 5., -52.]);
    assert_eq!(uv[first][0], uv[along_source_y][0]);
    assert!(uv[first][1] < uv[along_source_y][1]);
    let binding = primitive.material().normal_texture().unwrap();
    let image = &images[binding.texture().source().index()];
    assert_eq!(image.format, gltf::image::Format::R8G8B8);
    assert_eq!(&image.pixels[image.pixels.len() - 3..], &[128, 51, 230]);

    let (_tmp, invalid_path) = fixture(127);
    assert!(bake(&invalid_path, None).is_ok());
    let error = bake(&invalid_path, Some(Q16NormalMapY::DecreasingV)).unwrap_err();
    assert!(format!("{error:#}").contains("blue below the tangent plane"));
}

#[test]
fn q16_preview_higher_resolution_preserves_repeating_normal_detail_within_budget() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q16_archive_visual_preview_with_options_53rz, Q16NormalMapY, Q16PreviewOptions,
        Q16PreviewRegion,
    };

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_layers(
        &[
            (tile, None),
            ([100_001, 100_000], None),
            ([100_002, 100_000], None),
        ],
        &["Ground"],
    );
    let project = std::str::from_utf8(PROJECT_Q16)
        .unwrap()
        .replace("*MAX_EXTENTS 128 128", "*MAX_EXTENTS 192 128");
    let eco = ecosystem(&[("Ground", "cover.dds")]).replace("*NORMALREPEAT 12", "*NORMALREPEAT 16");
    let pixels: Vec<_> = (0..16)
        .map(|i| [if i % 2 == 0 { 32 } else { 224 }, 128, 230, 255])
        .collect();
    let normal = rgba32_dds(16, 1, &pixels);
    let (_tmp, path) = archive(&[
        ("Project.zon", project.as_bytes()),
        ("Custom.dat", &dat),
        ("Ground.eco", eco.as_bytes()),
        ("cover.dds", &solid_bc1(0xffff)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", &normal),
    ]);
    let bake = |side, max| {
        build_q16_archive_visual_preview_with_options_53rz(
            &path,
            "Project.zon",
            Q16PreviewRegion { min: tile, max },
            side,
            Q16PreviewOptions {
                normal_map_y: Some(Q16NormalMapY::DecreasingV),
                ..Default::default()
            },
        )
    };
    let low = bake(64, tile).unwrap();
    let high = bake(512, tile).unwrap();
    assert_eq!(low.stats.emitted_triangles, high.stats.emitted_triangles);
    let normals = |preview: &eqoxide_asset_server::eqg::terrain_source::Q16TerrainVisualPreview| {
        let binding = preview.normal_textures[&0];
        image::load_from_memory(&preview.scene.textures[binding.texture_index].png_bytes)
            .unwrap()
            .into_rgb8()
    };
    let low = normals(&low);
    let high = normals(&high);
    assert_eq!(high.dimensions(), (512, 512));
    assert!(low.pixels().all(|p| p[0].abs_diff(128) < 5));
    assert!(high.get_pixel(1, 0)[0] < 55);
    assert!(high.get_pixel(3, 0)[0] > 200);
    let error = bake(513, tile).unwrap_err();
    assert!(format!("{error:#}").contains("grid side"));
    let error = bake(512, [100_002, 100_000]).unwrap_err();
    assert!(format!("{error:#}").contains("texel budget exceeded"));
}

#[test]
fn q16_preview_cover_aliases_are_explicit_and_record_applied_providers() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q16_archive_visual_preview_with_cover_aliases_53rz, Q16CoverMapAlias,
        Q16PreviewRegion,
    };

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_layers(&[(tile, None)], &["Ground"]);
    let eco = ecosystem(&[("Sand", "missing.dds")]);
    let (_tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ground.eco", eco.as_bytes()),
        ("white.dds", &solid_bc1(0xffff)),
        ("red.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"normal"),
    ]);
    let build = |aliases: &[Q16CoverMapAlias]| {
        build_q16_archive_visual_preview_with_cover_aliases_53rz(
            &path,
            "Project.zon",
            Q16PreviewRegion {
                min: tile,
                max: tile,
            },
            33,
            aliases,
        )
    };
    let alias = |requested: &str, provider: &str| Q16CoverMapAlias {
        requested: requested.to_owned(),
        provider: provider.to_owned(),
    };

    let missing = build(&[]).unwrap_err();
    assert!(format!("{missing:#}").contains("missing archive member"));

    let white = build(&[alias("MiSsing.DDS", "WHITE.dds")]).unwrap();
    assert_eq!(
        white.stats.cover_map_aliases,
        [alias("missing.dds", "white.dds")]
    );
    let red = build(&[alias("missing.dds", "red.dds")]).unwrap();
    for (preview, expected) in [(&white, [255, 255, 255]), (&red, [255, 0, 0])] {
        let pixels = image::load_from_memory(&preview.scene.textures[0].png_bytes)
            .unwrap()
            .to_rgb8();
        assert_eq!(pixels.get_pixel(16, 16).0, expected);
    }
    assert_ne!(white.bake_revision, red.bake_revision);

    let with_unused = build(&[
        alias("unused.dds", "red.dds"),
        alias("missing.dds", "white.dds"),
    ])
    .unwrap();
    assert_eq!(
        with_unused.stats.cover_map_aliases,
        white.stats.cover_map_aliases
    );
    assert_eq!(with_unused.bake_revision, white.bake_revision);
    for (aliases, message) in [
        (
            vec![alias("missing.dds", "nowhere.dds")],
            "missing archive member",
        ),
        (vec![alias("white.dds", "red.dds")], "existing member"),
        (
            vec![
                alias("missing.dds", "white.dds"),
                alias("MISSING.DDS", "red.dds"),
            ],
            "duplicate",
        ),
    ] {
        let error = build(&aliases).unwrap_err();
        assert!(format!("{error:#}").contains(message), "{error:#}");
    }
}

#[test]
fn q16_preview_uses_first_base_texture_for_remaining_coverage() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q16_archive_visual_preview_53rz, Q16PreviewRegion,
    };

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_heights(&[(tile, None)], &["Ground", "Overlay"], |_, x, _| {
        if x < 8 {
            -10.
        } else {
            5.
        }
    });
    let ground = ecosystem(&[("Ground", "red.dds")]);
    let overlay = ecosystem(&[
        ("Excluded", "white.dds"),
        ("Blue", "blue.dds"),
        ("Green", "green.dds"),
    ])
    .replace("*MINHEIGHT -80", "*MINHEIGHT 10")
    .replace(
        "*LAYER Excluded\n*MINHEIGHT 10",
        "*LAYER Excluded\n*MINHEIGHT 40",
    );
    let build = |ground: &str, overlay: &str, dat: &[u8], side| {
        let (_tmp, path) = archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", dat),
            ("Ground.eco", ground.as_bytes()),
            ("Overlay.eco", overlay.as_bytes()),
            ("white.dds", &solid_bc1(0xffff)),
            ("red.dds", &solid_bc1(0xf800)),
            ("blue.dds", &solid_bc1(0x001f)),
            ("green.dds", &solid_bc1(0x07e0)),
            ("dust.dds", &solid_bc1(0xffff)),
            ("wind.dds", b"normal"),
        ]);
        build_q16_archive_visual_preview_53rz(
            &path,
            "Project.zon",
            Q16PreviewRegion {
                min: tile,
                max: tile,
            },
            side,
        )
    };
    let preview = build(&ground, &overlay, &dat, 33).unwrap();
    assert_eq!(preview.stats.base_layer_fill_texels, None);
    let pixels = image::load_from_memory(&preview.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgb8();
    assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0]);
    assert_eq!(pixels.get_pixel(0, 32).0, [255, 0, 0]);
    // The second and third overlay layers each have 50% eligibility.
    // With a full DAT mask, their linear weights are 25% blue and 50% green.
    assert_eq!(pixels.get_pixel(32, 32).0, [137, 188, 137]);
    // The DAT mask scales the completed overlay once (64 / 255 at this corner).
    assert_eq!(pixels.get_pixel(32, 0).0, [233, 99, 71]);

    let incomplete_base = ground.replace("*MINHEIGHT -80", "*MINHEIGHT 10");
    let filled = build(&incomplete_base, &overlay, &dat, 33).unwrap();
    assert_eq!(
        filled.stats.base_layer_fill_texels,
        Some(33 * 33 - filled.stats.padded_texels)
    );
    assert_eq!(
        filled.scene.textures[0].png_bytes,
        preview.scene.textures[0].png_bytes
    );

    // A later base texture can cover every sample even if the first one
    // has zero or partial coverage.
    let later_opaque = ecosystem(&[("Partial", "white.dds"), ("Ground", "red.dds")]).replace(
        "*LAYER Partial\n*MINHEIGHT -80",
        "*LAYER Partial\n*MINHEIGHT 10",
    );
    let covered = build(&later_opaque, &overlay, &dat, 33).unwrap();
    assert_eq!(covered.stats.base_layer_fill_texels, None);
    assert_eq!(
        covered.scene.textures[0].png_bytes,
        preview.scene.textures[0].png_bytes
    );

    // A partially masked opaque overlay shows the base through the mask.
    let opaque_overlay = ecosystem(&[("Blue", "blue.dds")]);
    let masked = build(&incomplete_base, &opaque_overlay, &dat, 64).unwrap();
    assert!(masked.stats.base_layer_fill_texels.unwrap() < 64 * 64);
    let pixels = image::load_from_memory(&masked.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgb8();
    assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0]);
    assert_eq!(pixels.get_pixel(63, 0).0, [224, 0, 137]);
    let mask = dat
        .windows(b"Overlay\0\x02\0\0\0".len())
        .position(|bytes| bytes == b"Overlay\0\x02\0\0\0")
        .unwrap()
        + b"Overlay\0\x02\0\0\0".len();
    let mut full_mask_dat = dat;
    full_mask_dat[mask..mask + 4].fill(255);
    let covered = build(&incomplete_base, &opaque_overlay, &full_mask_dat, 64).unwrap();
    assert_eq!(covered.stats.base_layer_fill_texels, None);
    let pixels = image::load_from_memory(&covered.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgb8();
    assert!(pixels.pixels().all(|pixel| pixel.0 == [0, 0, 255]));
}

fn blend_bmp() -> Vec<u8> {
    const OFFSET: usize = 54 + 256 * 4;
    let mut bytes = vec![0; OFFSET + 8];
    bytes[0..2].copy_from_slice(b"BM");
    for (offset, word) in [
        (2, bytes.len() as u32),
        (10, OFFSET as u32),
        (14, 40),
        (18, 2),
        (22, 2),
        (34, 8),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes[26..30].copy_from_slice(&[1, 0, 8, 0]);
    for index in 0..256 {
        bytes[54 + index * 4..57 + index * 4].fill(index as u8);
    }
    bytes[OFFSET..].copy_from_slice(&[0, 255, 0, 0, 119, 250, 0, 0]);
    bytes
}

#[test]
fn q16_preview_uses_named_grayscale_blend_map_for_partial_eco_layer() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q16_archive_visual_preview_53rz, inspect_q16_archive_diffuse_boundary_53rz,
        Q16PreviewRegion,
    };

    let bytes = dat_v21_with_layers(
        &[([100_000, 100_000], None), ([100_001, 100_000], None)],
        &["Ground"],
    );
    let text = ecosystem(&[("Ground", "cover.dds"), ("Feather", "red.dds")]);
    let (base, feather) = text.split_once("*LAYER Feather").unwrap();
    let feather = feather
        .replace(
            "*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10",
            "*MINHEIGHT 20 *MAXHEIGHT 120 *HEIGHTTOL 20",
        )
        .replace(
            "*BLENDMAP default.bmp",
            "*BLENDMAP pathmask.bmp\n*BLENDSOFTNESS 20",
        );
    let eco = format!("{base}*LAYER Feather{feather}");
    let map = blend_bmp();
    let white = solid_bc1(0xffff);
    let red = solid_bc1(0xf800);
    let archive_with_map = |map: &[u8]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &bytes),
            ("Ground.eco", eco.as_bytes()),
            ("PATHMASK.BMP", map),
            ("cover.dds", &white),
            ("red.dds", &red),
            ("dust.dds", &white),
            ("wind.dds", b"bound normal"),
        ])
    };
    let (_tmp, path) = archive_with_map(&map);
    let report = inspect_q16_archive_diffuse_boundary_53rz(&path, "Project.zon", 3).unwrap();
    let source = report.overlay.materials.ecosystems[0].texture_layers[1]
        .blend_map
        .as_ref()
        .unwrap();
    assert_eq!(source.member, "PATHMASK.BMP");
    assert_eq!(source.softness, 20);
    let report = report.diffuse_boundary;
    assert_eq!(report.decoded_blend_bytes, Some(4));
    assert_eq!(report.decoded_textures, 4);
    assert_eq!(report.different_diffuse_samples, 3);
    assert_eq!(report.max_diffuse_channel_difference, 255);

    let preview = build_q16_archive_visual_preview_53rz(
        &path,
        "Project.zon",
        Q16PreviewRegion {
            min: [100_000, 100_000],
            max: [100_001, 100_000],
        },
        17,
    )
    .unwrap();
    let pixels = image::load_from_memory(&preview.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgb8();
    assert_eq!(pixels.get_pixel(0, 0).0, [255, 164, 164]);
    assert_eq!(pixels.get_pixel(0, 16).0, [255, 255, 255]);
    assert_eq!(pixels.get_pixel(16, 16).0, [255, 0, 0]);

    let mut colored = map;
    colored[54 + 4 * 119] = 0;
    let (_tmp, path) = archive_with_map(&colored);
    let error = inspect_q16_archive_diffuse_boundary_53rz(&path, "Project.zon", 3).unwrap_err();
    assert!(format!("{error:#}").contains("identity grayscale palette"));
}

#[test]
fn q16_preview_shares_matching_color_and_normal_textures_across_a_rectangle() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q16_archive_visual_preview_with_options_53rz, Q16NormalMapY, Q16PreviewOptions,
            Q16PreviewRegion,
        },
        static_scene::{
            write_static_visual_with_pbr_bindings, StaticMaterialProfile, StaticPbrBindings,
        },
    };
    use image::GenericImageView;

    let min = [100_000, 100_000];
    let max = [100_001, 100_001];
    let tiles = [
        (max, None),
        (min, None),
        ([min[0], max[1]], None),
        ([max[0], min[1]], None),
    ];
    let eco = ecosystem(&[("Ground", "cover.dds")]);
    let normal = rgba32_dds(2, 1, &[[96, 164, 230, 255], [208, 128, 230, 255]]);
    let fixture = |tiles: &[([i32; 2], Option<[u32; 4]>)]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat_v21_with_layers(tiles, &["Ground"])),
            ("Ground.eco", eco.as_bytes()),
            ("cover.dds", &solid_bc1(0xffff)),
            ("dust.dds", &solid_bc1(0xffff)),
            ("wind.dds", &normal),
        ])
    };
    let (tmp, path) = fixture(&tiles);
    let side = 33;
    let bake = |path: &std::path::Path, shared_tile_textures, group_tile_textures| {
        build_q16_archive_visual_preview_with_options_53rz(
            path,
            "Project.zon",
            Q16PreviewRegion { min, max },
            side,
            Q16PreviewOptions {
                normal_map_y: Some(Q16NormalMapY::IncreasingV),
                shared_tile_textures,
                group_tile_textures,
                ..Default::default()
            },
        )
    };
    let separate = bake(&path, false, false).unwrap();
    let shared = bake(&path, true, false).unwrap();
    assert_eq!(separate.scene.textures.len(), 8);
    assert_eq!(shared.scene.textures.len(), 2);
    assert_eq!(shared.stats.shared_texture_size, Some([65, 65]));
    assert_ne!(separate.bake_revision, shared.bake_revision);

    let file = tmp.path().join("shared.glb");
    write_static_visual_with_pbr_bindings(
        &shared.scene,
        &Default::default(),
        StaticMaterialProfile::ScalarPbrV1,
        StaticPbrBindings {
            emission: &Default::default(),
            normal_textures: &shared.normal_textures,
        },
        &shared.bake_revision,
        &file,
    )
    .unwrap();
    let (doc, buffers, images) = gltf::import(&file).unwrap();
    assert_eq!(images.len(), 2);
    let width = side * 2 - 1;
    let atlas: Vec<_> = images
        .into_iter()
        .map(|decoded| {
            image::RgbImage::from_raw(decoded.width, decoded.height, decoded.pixels).unwrap()
        })
        .collect();
    assert!(atlas
        .iter()
        .all(|image| image.dimensions() == (width, width)));
    let mut central_uv = None;
    for (index, mesh) in doc.meshes().enumerate() {
        let primitive = mesh.primitives().next().unwrap();
        let material = primitive.material();
        let color = material
            .pbr_metallic_roughness()
            .base_color_texture()
            .unwrap();
        let normal = material.normal_texture().unwrap();
        assert_eq!(color.texture().source().index(), 0);
        assert_eq!(normal.texture().source().index(), 1);
        let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
        let position = reader.read_positions().unwrap().next().unwrap();
        let col = u32::from(position[0] > 0.);
        let row = u32::from(position[2] < 0.);
        let uv: Vec<_> = reader.read_tex_coords(0).unwrap().into_f32().collect();
        let at_center = (16 * (1 - row) * 17 + 16 * (1 - col)) as usize;
        assert_eq!(*central_uv.get_or_insert(uv[at_center]), uv[at_center]);
        for (plane, image) in atlas.iter().enumerate() {
            let expected =
                image::load_from_memory(&separate.scene.textures[2 * index + plane].png_bytes)
                    .unwrap()
                    .into_rgb8();
            let tile = image.view(col * (side - 1), row * (side - 1), side, side);
            assert_eq!(tile.to_image(), expected);
        }
        let before = &separate.scene.meshes[index];
        let after = &shared.scene.meshes[index];
        assert_eq!(before.positions, after.positions);
        assert_eq!(before.normals, after.normals);
        assert_eq!(before.primitives[0].indices, after.primitives[0].indices);
    }

    let (_tmp, sparse) = fixture(&tiles[..3]);
    assert!(bake(&sparse, true, false)
        .unwrap_err()
        .to_string()
        .contains("complete rectangle"));
    let grouped = bake(&sparse, false, true).unwrap();
    assert_eq!(grouped.stats.texture_groups.len(), 2);
    assert_eq!(grouped.scene.textures.len(), 4);
    assert_eq!(grouped.scene.meshes.len(), 3);
    let named = |coordinate: [i32; 2]| {
        grouped
            .scene
            .meshes
            .iter()
            .position(|mesh| mesh.name == format!("terrain {} {}", coordinate[0], coordinate[1]))
            .unwrap()
    };
    let bottom = named(min);
    let top = named([min[0], max[1]]);
    let separate = named(max);
    let base = |i: usize| grouped.scene.materials[i].texture_index.unwrap();
    assert_eq!(base(bottom), base(top));
    assert_ne!(base(top), base(separate));
    assert_eq!(grouped.normal_textures[&top].texture_index, base(top) + 1);
    assert_eq!(
        grouped.scene.meshes[bottom].uvs[16 * 17],
        grouped.scene.meshes[top].uvs[0]
    );
}

#[test]
fn q16_terrain_preview_writes_editable_pbr_glb_with_holes_and_shared_colors() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{build_q16_archive_visual_preview_53rz, Q16PreviewRegion},
        static_scene::{write_static_visual_with_material_policy, StaticMaterialPolicy},
    };

    let mut bytes = dat_v21_with_heights(
        &[
            ([99_999, 100_001], None),
            ([100_001, 100_000], None),
            ([100_000, 100_000], None),
        ],
        &["Ground"],
        |[tile_x, _], x, _| if tile_x == 100_001 { 4. * x as f32 } else { 0. },
    );
    // This neighboring tile contributes a surface at the corner and has no material provider.
    let offset = libeq_eqg::terrain_dat::parse_packed_v21(&bytes, 16)
        .unwrap()
        .tiles()[0]
        .common
        .layers[0]
        .name
        .byte_offset;
    bytes[offset..offset + 6].copy_from_slice(b"Unused");
    let eco = ecosystem(&[("Ground", "cover.dds"), ("Slope", "slope.dds")]).replace(
        "*LAYER Slope\n*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10\n*MINSLOPE 0 *MAXSLOPE 120 *SLOPETOL 8",
        "*LAYER Slope\n*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10\n*MINSLOPE 30 *MAXSLOPE 60 *SLOPETOL 0",
    );
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &bytes),
        ("Ground.eco", eco.as_bytes()),
        ("cover.dds", &solid_bc1(0xffff)),
        ("slope.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"bound normal"),
    ]);
    let before = std::fs::read(&path).unwrap();
    let region = Q16PreviewRegion {
        min: [100_000, 100_000],
        max: [100_001, 100_000],
    };
    let build =
        |region, side| build_q16_archive_visual_preview_53rz(&path, "Project.zon", region, side);
    let baked = build(region, 33).unwrap();
    assert_eq!(baked.stats.emitted_tiles, 2);
    assert_eq!(baked.stats.shared_surfaces.reconciled_groups, 33);
    assert!(baked.stats.padded_texels > 0);
    assert!(build(region, 16)
        .unwrap_err()
        .to_string()
        .contains("grid side"));

    let single = build(
        Q16PreviewRegion {
            min: region.max,
            max: region.max,
        },
        33,
    )
    .unwrap();
    assert_eq!(single.stats.emitted_tiles, 1);
    assert_eq!(single.stats.shared_surfaces.reconciled_groups, 33);
    assert_eq!(
        single.scene.textures[0].png_bytes,
        baked.scene.textures[1].png_bytes
    );
    assert_eq!(
        single.scene.meshes[0].normals,
        baked.scene.meshes[1].normals
    );
    assert_ne!(single.bake_revision, baked.bake_revision);

    let output = tmp.path().join("preview.glb");
    write_static_visual_with_material_policy(
        &baked.scene,
        &StaticMaterialPolicy::default(),
        &baked.bake_revision,
        &output,
    )
    .unwrap();
    let (doc, buffers, images) = gltf::import(&output).unwrap();
    assert_eq!(images.len(), 2);
    let mut triangles = 0;
    for (tile, mesh) in doc.meshes().enumerate() {
        let primitive = mesh.primitives().next().unwrap();
        let material = primitive.material();
        let pbr = material.pbr_metallic_roughness();
        assert_eq!(pbr.metallic_factor(), 0.);
        assert_eq!(pbr.roughness_factor(), 1.);
        assert_eq!(
            pbr.base_color_texture().unwrap().texture().source().index(),
            tile
        );
        assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Opaque);
        let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
        let points: Vec<_> = reader
            .read_positions()
            .unwrap()
            .map(glam::Vec3::from)
            .collect();
        let uv: Vec<_> = reader.read_tex_coords(0).unwrap().into_f32().collect();
        assert_eq!(uv[0], [0.5 / 33.; 2]);
        assert_eq!(uv[288], [32.5 / 33.; 2]);
        assert_eq!(points[0], glam::Vec3::new(tile as f32 * 64., 0., 0.));
        let indices: Vec<_> = reader.read_indices().unwrap().into_u32().collect();
        let normals: Vec<_> = reader
            .read_normals()
            .unwrap()
            .map(glam::Vec3::from)
            .collect();
        let boundary_corner = if tile == 0 { 16 } else { 0 };
        assert!(indices.contains(&(boundary_corner as u32)));
        let angle = std::f32::consts::FRAC_PI_8;
        let shared_normal = glam::Vec3::new(-angle.sin(), angle.cos(), 0.);
        assert!(normals[boundary_corner].abs_diff_eq(shared_normal, 1.0e-6));
        let (outer_corner, unshared_normal) = if tile == 0 {
            (0, glam::Vec3::Y)
        } else {
            (16, glam::Vec3::new(-1., 1., 0.).normalize())
        };
        assert!(normals[outer_corner].abs_diff_eq(unshared_normal, 1.0e-6));
        for t in indices.chunks_exact(3) {
            let (a, b, c) = (
                points[t[0] as usize],
                points[t[1] as usize],
                points[t[2] as usize],
            );
            assert!((b - a).cross(c - a).y > 0.);
            let center = (a + b + c) / 3.;
            let x = center.x - tile as f32 * 64.;
            assert!(!((44. ..48.).contains(&x) && (28. ..32.).contains(&-center.z)));
            triangles += 1;
        }
    }
    assert_eq!(triangles, baked.stats.emitted_triangles);
    let left = image::load_from_memory(&baked.scene.textures[0].png_bytes)
        .unwrap()
        .into_rgb8();
    let right = image::load_from_memory(&baked.scene.textures[1].png_bytes)
        .unwrap()
        .into_rgb8();
    for y in 0..33 {
        assert_eq!(left.get_pixel(32, y), right.get_pixel(0, y));
    }
    assert_eq!(right.get_pixel(20, 16).0, [255, 0, 0]);
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn q16_diffuse_boundaries_distinguish_detail_when_cover_matches() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_q16_archive_diffuse_boundary_53rz,
        inspect_q16_archive_filtered_diffuse_boundary_53rz,
        inspect_q16_archive_shared_diffuse_boundary_53rz,
    };

    let bytes = dat_v21_with_layers(
        &[([100_001, 100_000], None), ([100_000, 100_000], None)],
        &["Ground", "Overlay"],
    );
    let base = ecosystem(&[("Ground", "cover.dds")]);
    let overlay = ecosystem(&[("Overlay", "cover.dds")]).replace("dust.dds", "blue.dds");
    let white = solid_bc1(0xffff);
    let red = solid_bc1(0xf800);
    let blue = solid_bc1(0x001f);
    let (_tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &bytes),
        ("Ground.eco", base.as_bytes()),
        ("Overlay.eco", overlay.as_bytes()),
        ("cover.dds", &white),
        ("dust.dds", &red),
        ("blue.dds", &blue),
        ("wind.dds", b"this report does not decode normals"),
    ]);
    let report = inspect_q16_archive_diffuse_boundary_53rz(&path, "Project.zon", 3).unwrap();
    assert_eq!(report.schema, "eqg-terrain-q16-v21-diffuse-boundary-v1");
    assert_eq!(report.overlay.overlay_boundary.weight_steps, 3);
    let stats = report.diffuse_boundary;
    assert_eq!(stats.decoded_textures, 3);
    assert_eq!(stats.decoded_rgba_bytes, 192);
    assert_eq!(stats.different_cover_samples, 0);
    assert_eq!(stats.different_diffuse_samples, 3);
    assert_eq!(stats.same_layer_order_different_diffuse_samples, 3);
    assert_eq!(stats.max_cover_channel_difference, 0);
    assert_eq!(stats.max_diffuse_channel_difference, 187);
    assert!(stats.filtered_detail.is_none());

    let filtered =
        inspect_q16_archive_filtered_diffuse_boundary_53rz(&path, "Project.zon", 3).unwrap();
    let stats = filtered.diffuse_boundary.filtered_detail.unwrap();
    assert_eq!(stats.different_samples, 3);
    assert_eq!(stats.max_channel_difference, 187);
    assert_eq!(stats.filter_bytes, 2 * 5 * 5 * 12);
    assert_eq!(stats.smaller_difference_samples, 0);
    assert_eq!(stats.larger_difference_samples, 0);

    let shared = inspect_q16_archive_shared_diffuse_boundary_53rz(&path, "Project.zon", 3)
        .unwrap()
        .diffuse_boundary
        .shared_surfaces
        .unwrap();
    assert_eq!(shared.reconciliation.reconciled_groups, 3);
    assert_eq!(shared.different_samples, 3);
    assert_eq!(shared.max_channel_difference, 187);
    assert_eq!(shared.smaller_difference_samples, 0);
    assert_eq!(shared.larger_difference_samples, 0);
}

#[test]
fn q16_overlay_boundaries_sample_opposite_edges_in_source_xy() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_overlay_boundary_coverage_53rz;

    let eco = ecosystem(&[("Layer", "cover.dds")]);
    // Compare the far column or row of [0, 64, 128, 255] to the neighbor's
    // near column or row. The east neighbor differs by one byte at one end.
    for (neighbor, mask, steps) in [
        ([100_001, 100_000], [64, 0, 254, 0], 1),
        ([100_000, 100_001], [128, 255, 0, 0], 0),
    ] {
        let mut bytes = dat_v21_with_layers(
            &[(neighbor, None), ([100_000, 100_000], None)],
            &["Ground", "Overlay"],
        );
        let end = libeq_eqg::terrain_dat::parse_packed_v21(&bytes, 16)
            .unwrap()
            .tiles()[0]
            .common
            .layers[1]
            .coverage
            .as_ref()
            .unwrap()
            .source_range
            .end;
        bytes[end - mask.len()..end].copy_from_slice(&mask);
        let (_tmp, path) = archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &bytes),
            ("Ground.eco", eco.as_bytes()),
            ("Overlay.eco", eco.as_bytes()),
            ("cover.dds", b"cover"),
            ("dust.dds", b"detail"),
            ("wind.dds", b"normal"),
        ]);
        let report =
            inspect_q16_archive_overlay_boundary_coverage_53rz(&path, "Project.zon", 3).unwrap();
        assert_eq!(
            report.schema,
            "eqg-terrain-q16-v21-overlay-boundary-coverage-v1"
        );
        let stats = report.overlay_boundary;
        assert_eq!(stats.sample_side, 3);
        assert_eq!(stats.adjacent_tile_pairs, 1);
        assert_eq!(stats.different_layer_order_pairs, 0);
        assert_eq!(stats.paired_surface_samples, 3);
        assert_eq!(stats.one_sided_surface_samples, 0);
        assert_eq!(stats.ambiguous_surface_samples, 0);
        assert_eq!(stats.weight_steps, steps);
        assert_eq!(stats.same_layer_order_weight_steps, steps);
        assert!((stats.max_weight_difference - steps as f64 / 255.).abs() < 1e-12);
        let invalid = inspect_q16_archive_overlay_boundary_coverage_53rz(&path, "Project.zon", 1)
            .unwrap_err();
        assert!(invalid.to_string().contains("coverage grid side"));
    }
}

#[test]
fn q16_material_sources_refuse_unbound_or_unsupported_inputs() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_materials_53rz;

    let dat = dat_v21_with_layers(&[([100_000, 100_000], None)], &["Ground"]);
    let valid = ecosystem(&[("Sand", "cover.dds")]);
    let cases = [
        (
            valid.replace("cover.dds", "absent.dds"),
            "missing archive member",
        ),
        (
            valid.replace("cover.dds", "../cover.dds"),
            "unsafe resource name",
        ),
        (
            valid.replace(
                "*BLENDMAP default.bmp",
                "*BLENDMAP custom.bmp\n*BLENDSOFTNESS 20",
            ),
            "missing archive member",
        ),
        (
            valid.replace("*NORMALREPEAT 12", "*NORMALREPEAT 0"),
            "positive",
        ),
        (
            valid.replace("*MINHEIGHT -80", "*MINHEIGHT 500"),
            "height interval",
        ),
        (
            valid.replace("*MAXSLOPE 120", "*MAXSLOPE NaN"),
            "slope interval",
        ),
        (
            valid.replace("*NORMALMAP wind.dds", ""),
            "missing *NORMALMAP",
        ),
        (
            valid.replace(
                "*NORMALMAP wind.dds",
                "*NORMALMAP wind.dds *NORMALMAP wind.dds",
            ),
            "duplicate",
        ),
        (
            valid.replace("*END_LAYER", "*CHILDLAYER Child *END_CHILDLAYER *END_LAYER"),
            "child texture layers",
        ),
    ];
    for (eco, expected) in cases {
        let (_tmp, path) = archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat),
            ("Ground.eco", eco.as_bytes()),
            ("cover.dds", b"cover"),
            ("dust.dds", b"detail"),
            ("wind.dds", b"normal"),
        ]);
        let error = inspect_q16_archive_materials_53rz(&path, "Project.zon").unwrap_err();
        assert!(
            format!("{error:#}").contains(expected),
            "{expected}: {error:#}"
        );
    }
}

#[test]
fn q16_base_coverage_samples_tilted_surface_and_hole_in_source_axes() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_base_coverage_53rz;

    let dat = dat_v21_with_heights(
        &[([100_000, 100_000], None), ([100_001, 100_000], None)],
        &["Base"],
        |[x_tile, _], x, y| 2.0 * ((x_tile - 100_000) * 16 + x as i32) as f32 + y as f32,
    );
    let mut base = ecosystem(&[("Base", "cover.dds"), ("Slope", "ridge.dds")]);
    let from = "*LAYER Slope\n*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10\n*MINSLOPE 0 *MAXSLOPE 120 *SLOPETOL 8";
    let to = "*LAYER Slope\n*MINHEIGHT 24 *MAXHEIGHT 60 *HEIGHTTOL 4\n*MINSLOPE 28 *MAXSLOPE 35 *SLOPETOL 0";
    assert!(base.contains(from));
    base = base.replace(from, to);
    let (_tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Base.eco", base.as_bytes()),
        ("cover.dds", b"cover"),
        ("ridge.dds", b"ridge"),
        ("dust.dds", b"detail"),
        ("wind.dds", b"normal"),
    ]);
    for side in [0, 1, 257, u32::MAX] {
        let error = inspect_q16_archive_base_coverage_53rz(&path, "Project.zon", side).unwrap_err();
        assert!(format!("{error:#}").contains("coverage grid side"));
    }
    let report = inspect_q16_archive_base_coverage_53rz(&path, "Project.zon", 33).unwrap();
    let result = report.coverage;
    let mut nonzero = 0;
    let mut partial = 0;
    for x_start in [0, 32] {
        for y in 0..33 {
            for x in 0..33 {
                if (x, y) == (23, 15) {
                    continue;
                }
                let height = x_start as f64 + x as f64 + y as f64 / 2.0;
                if 20.0 < height && height < 64.0 {
                    nonzero += 1;
                    partial += u64::from(!(24.0..=60.0).contains(&height));
                }
            }
        }
    }
    assert_eq!(result.sample_side, 33);
    assert_eq!(result.surface_samples, 2 * 33 * 33 - 2);
    assert_eq!(result.absent_samples, 2);
    assert_eq!(result.uncovered_samples, 0);
    assert_eq!(result.shared_edge_samples, 33);
    assert_eq!(result.different_edge_heights, 0);
    assert_eq!(result.different_edge_slopes, 0);
    assert!(result.max_edge_slope_difference_degrees < 1e-12);
    assert_eq!(result.same_base_edge_weight_steps, 0);
    assert_eq!(result.ambiguous_surface_samples, 0);
    let counts = &result.layers_by_ecosystem[0];
    assert_eq!(counts[0].nonzero_samples, result.surface_samples);
    assert_eq!(counts[1].nonzero_samples, nonzero);
    assert_eq!(counts[1].partial_samples, partial);
    assert_eq!(counts[1].quantized_weight_differences, 0);
}

#[test]
fn q16_shared_boundary_eliminates_same_ecosystem_weight_steps() {
    use eqoxide_asset_server::eqg::terrain_source::{
        inspect_q16_archive_shared_boundary_coverage_53rz,
        inspect_q16_archive_shared_diffuse_boundary_53rz,
    };

    let dat = dat_v21_with_heights(
        &[([100_000, 100_000], None), ([100_001, 100_000], None)],
        &["Base"],
        |[tile_x, _], x, _| {
            if tile_x == 100_001 {
                4.0 * x as f32
            } else {
                0.0
            }
        },
    );
    let mut base = ecosystem(&[("Base", "cover.dds"), ("Slope", "ridge.dds")]);
    let from = "*LAYER Slope\n*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10\n*MINSLOPE 0 *MAXSLOPE 120 *SLOPETOL 8";
    let to = "*LAYER Slope\n*MINHEIGHT -80 *MAXHEIGHT 120 *HEIGHTTOL 10\n*MINSLOPE 30 *MAXSLOPE 60 *SLOPETOL 0";
    assert!(base.contains(from));
    base = base.replace(from, to);
    let (_tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Base.eco", base.as_bytes()),
        ("cover.dds", &solid_bc1(0xffff)),
        ("ridge.dds", &solid_bc1(0xf800)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"normal"),
    ]);

    let report =
        inspect_q16_archive_shared_boundary_coverage_53rz(&path, "Project.zon", 33).unwrap();
    let before = &report.baseline.coverage;
    assert_eq!(before.shared_edge_samples, 33);
    assert_eq!(before.different_edge_heights, 0);
    assert_eq!(before.same_base_edge_weight_steps, 33);
    assert!((before.max_edge_slope_difference_degrees - 45.0).abs() < 1.0e-9);

    let after = report.shared_boundary;
    assert_eq!(after.reconciled_groups, 33);
    assert_eq!(after.reconciled_samples, 66);
    assert_eq!(after.refused_groups, 0);
    assert_eq!(after.differences.different_edge_slopes, 0);
    assert_eq!(after.differences.same_base_edge_weight_steps, 0);
    assert_eq!(after.differences.max_same_base_edge_weight_difference, 0.0);

    let diffuse = inspect_q16_archive_shared_diffuse_boundary_53rz(&path, "Project.zon", 33)
        .unwrap()
        .diffuse_boundary;
    let independent = diffuse.filtered_detail.unwrap();
    assert_eq!(independent.different_samples, 33);
    assert_eq!(independent.max_channel_difference, 255);
    let shared = diffuse.shared_surfaces.unwrap();
    assert_eq!(shared.reconciliation.reconciled_groups, 33);
    assert_eq!(shared.reconciliation.reconciled_samples, 66);
    assert_eq!(shared.smaller_difference_samples, 33);
    assert_eq!(shared.different_samples, 0);
    assert_eq!(shared.max_channel_difference, 0);
}

fn dat_v21_with_preview_placements(tile: [i32; 2], names: &[&str], group: &[u8]) -> Vec<u8> {
    let mut bytes = dat_v21_with_layers(&[(tile, None)], &["Ground"]);
    bytes.truncate(bytes.len() - 16);
    bytes.extend((names.len() as u32).to_le_bytes());
    for (index, name) in names.iter().enumerate() {
        bytes.extend(name.as_bytes());
        bytes.extend([0, 0]);
        for anchor in [100_001_i32, 99_999] {
            bytes.extend(anchor.to_le_bytes());
        }
        for value in [10. + index as f32, -3., 6., 0., 0., 90., 2., 2., 2.] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(0);
    }
    bytes.extend([0; 8]);
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(group);
    bytes.push(0);
    for anchor in tile {
        bytes.extend(anchor.to_le_bytes());
    }
    for value in [4.0f32, 8., 2., 0., 0., 0., 1., 1., 1., 0.] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

fn authored_preview_cutout() -> Vec<u8> {
    authored_preview_model(
        "Test cutout",
        "Chroma_MPLBasicAT.fx",
        &[("e_TextureDiffuse0", "paint.dds")],
    )
}

fn authored_preview_model(name: &str, shader: &str, textures: &[(&str, &str)]) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut push_string = |value: &str| {
        let offset = strings.len() as u32;
        strings.extend(value.as_bytes());
        strings.push(0);
        offset
    };
    let name = push_string(name);
    let shader = push_string(shader);
    let texture_offsets: Vec<_> = textures
        .iter()
        .map(|(property, member)| (push_string(property), push_string(member)))
        .collect();
    let mut model = b"EQGM".to_vec();
    for value in [3, strings.len() as u32, 1, 3, 3, 0] {
        model.extend(value.to_le_bytes());
    }
    model.extend(strings);
    for value in [73, name, shader, textures.len() as u32] {
        model.extend(value.to_le_bytes());
    }
    for (property, member) in texture_offsets {
        for value in [property, 2, member] {
            model.extend(value.to_le_bytes());
        }
    }
    for (point, color, uv) in [
        ([1.0f32, 2., 3.], 0x80313233u32, [0.25f32, 0.5]),
        ([3., 2., 3.], 0xff313233, [0.5, 0.5]),
        ([1., 5., 3.], 0x00313233, [0.25, 0.75]),
    ] {
        for value in point.into_iter().chain([0., 0., 2.]) {
            model.extend(value.to_le_bytes());
        }
        model.extend(color.to_le_bytes());
        for value in uv.into_iter().chain([0., 0.]) {
            model.extend(value.to_le_bytes());
        }
    }
    for words in [[0u32, 1, 2, 0, 0], [0, 0, 2, 0, 0], [0, 1, 2, u32::MAX, 0]] {
        for word in words {
            model.extend(word.to_le_bytes());
        }
    }
    model
}

#[test]
fn q16_packages_bake_a_shared_editable_glow_texture() {
    use eqoxide_asset_server::{
        cas::Cas,
        eqg::terrain_source::{bake_q16_archive_scene_package_53rz, Q16PreviewOptions},
        manifest::ManifestStore,
    };

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_preview_placements(tile, &["Lantern", "Beacon"], b"NoGroup");
    let ground = ecosystem(&[("Ground", "cover.dds")]);
    let diffuse = [[128, 255, 64, 0], [128, 17, 255, 93]];
    let paint = rgba32_dds(2, 1, &diffuse);
    let glow = rgba32_dds(2, 1, &[[128, 0, 255, 255], [255, 128, 64, 0]]);
    let model = authored_preview_model(
        "Test glow",
        "Opaque_MaxCG1.fx",
        &[
            ("e_TextureGlow0", "glow.dds"),
            ("e_TextureDiffuse0", "paint.dds"),
        ],
    );
    let cover = solid_bc1(0xffff);
    let fixture = |glow: &[u8]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat),
            ("Ground.eco", ground.as_bytes()),
            ("cover.dds", &cover),
            ("dust.dds", &cover),
            ("wind.dds", b"bound terrain normal"),
            ("Lantern.mod", &model),
            ("Beacon.mod", &model),
            ("paint.dds", &paint),
            ("Glow.dds", glow),
        ])
    };
    let (temp, path) = fixture(&glow);
    let store = temp.path().join("offline");
    let bake = |path: &std::path::Path| {
        bake_q16_archive_scene_package_53rz(
            path,
            "Project.zon",
            "authored",
            17,
            Q16PreviewOptions {
                include_direct_models: true,
                ..Default::default()
            },
            &store,
        )
    };
    let report = bake(&path).unwrap();
    assert_bound_package(&store, &report);
    let manifests = ManifestStore::new(&store);
    let manifest = manifests.load_latest("zone/authored").unwrap();
    assert!(manifest
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == "pbr-emission-v1"));
    let file = manifest
        .files
        .iter()
        .find(|file| file.path == "visual.glb")
        .unwrap();
    let cas = Cas::new(&store);
    let bytes: Vec<_> = file
        .chunks
        .iter()
        .flat_map(|hash| cas.get(hash).unwrap())
        .collect();
    let (scene, buffers, _) = gltf::import_slice(&bytes).unwrap();
    let materials: Vec<_> = scene
        .materials()
        .filter(|row| row.name() == Some("Test glow"))
        .collect();
    assert_eq!(materials.len(), 2);
    let mut derived = None;
    for material in materials {
        assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Opaque);
        assert_eq!(material.emissive_factor(), [1.; 3]);
        let base = material
            .pbr_metallic_roughness()
            .base_color_texture()
            .unwrap();
        let emissive = material.emissive_texture().unwrap();
        assert_eq!(base.tex_coord(), 0);
        assert_eq!(emissive.tex_coord(), 0);
        assert_ne!(base.texture().index(), emissive.texture().index());
        let index = emissive.texture().index();
        assert_eq!(*derived.get_or_insert(index), index);
        let decode = |texture: gltf::Texture<'_>| {
            let gltf::image::Source::View { view, .. } = texture.source().source() else {
                panic!("expected embedded PNG");
            };
            let data =
                &buffers[view.buffer().index()].0[view.offset()..view.offset() + view.length()];
            image::load_from_memory(data).unwrap()
        };
        assert_eq!(
            decode(base.texture())
                .into_rgba8()
                .pixels()
                .map(|pixel| pixel.0)
                .collect::<Vec<_>>(),
            diffuse
        );
        let image::DynamicImage::ImageRgba16(emitted) = decode(emissive.texture()) else {
            panic!("expected 16-bit emissive PNG");
        };
        assert_eq!(
            emitted.pixels().map(|pixel| pixel.0).collect::<Vec<_>>(),
            [[15665, 0, 16448, 65535], [32896, 1025, 16448, 65535]]
        );
    }

    let (_temp, mismatched) = fixture(&rgba32_dds(1, 1, &[[255; 4]]));
    let error = bake(&mismatched).unwrap_err();
    assert!(format!("{error:#}").contains("diffuse and glow images of the same dimensions"));
    assert_eq!(
        manifests.load_latest("zone/authored").unwrap().revision,
        report.manifest_revision
    );
}

#[test]
fn q16_direct_collision_uses_source_flags_and_shares_unscaled_model_positions() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            bake_q16_archive_collision_53rz, bake_q16_archive_collision_with_profile_53rz,
            bake_q16_archive_terrain_collision_53rz, Q16CollisionSelection,
        },
        static_collision::{CollisionGeometryProfile, LOCAL_TRIANGLES_CAPABILITY},
    };
    use glam::{Mat4, Vec3};

    let dat = dat_v21_with_preview_placements(
        [100_000, 100_000],
        &["Ledger", "LEDGER", "Ghost"],
        b"MissingGroup",
    );
    let mut model = authored_preview_cutout();
    let first_flag = model.len() - 44;
    model[first_flag..first_flag + 4].copy_from_slice(&1u32.to_le_bytes());
    let mut ghost = model.clone();
    let last_flag = ghost.len() - 4;
    ghost[last_flag..].copy_from_slice(&1u32.to_le_bytes());
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ledger.MOD", &model),
        ("Ghost.MOD", &ghost),
    ]);
    let output = tmp.path().join("inspect.glb");
    let terrain = bake_q16_archive_terrain_collision_53rz(&path, "Project.zon", &output).unwrap();
    assert!(serde_json::to_value(&terrain)
        .unwrap()
        .get("direct_models")
        .is_none());
    let bake = |path| {
        bake_q16_archive_collision_53rz(
            path,
            "Project.zon",
            &output,
            Q16CollisionSelection::TerrainAndDirectModels,
        )
    };
    let report = bake(&path).unwrap();
    assert_ne!(report.bake_revision, terrain.bake_revision);
    assert_eq!(report.collision_triangles, terrain.collision_triangles);
    let direct = report.direct_models.unwrap();
    assert_eq!((direct.instances, direct.instanced_triangles), (2, 2));
    let ledger = &direct.models["Ledger.MOD"];
    assert_eq!(ledger.placements, 2);
    assert_eq!(ledger.triangles, 1);
    assert_eq!(ledger.excluded_by_flag, 1);
    assert_eq!(ledger.omitted_zero_area_triangles, 1);
    let ghost_report = &direct.models["Ghost.MOD"];
    assert_eq!(ghost_report.placements, 1);
    assert_eq!(ghost_report.triangles, 0);
    assert_eq!(ghost_report.excluded_by_flag, 2);

    let (doc, buffers, _) = gltf::import(&output).unwrap();
    assert_eq!(doc.meshes().len(), 2);
    let primitive = doc.meshes().nth(1).unwrap().primitives().next().unwrap();
    let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()].0));
    assert_eq!(reader.read_positions().unwrap().next(), Some([1., 3., -2.]));
    assert_eq!(
        reader
            .read_indices()
            .unwrap()
            .into_u32()
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    for (index, node) in doc.nodes().skip(1).enumerate() {
        assert_eq!(node.mesh().unwrap().index(), 1);
        let matrix = Mat4::from_cols_array_2d(&node.transform().matrix());
        assert!(matrix
            .transform_point3(Vec3::new(1., 3., -2.))
            .abs_diff_eq(Vec3::new(70. + index as f32, 12., 65.), 1.0e-4));
    }

    let previous = std::fs::read(&output).unwrap();
    let (_tmp, missing) = archive(&[("Project.zon", PROJECT_Q16), ("Custom.dat", &dat)]);
    assert!(format!("{:#}", bake(&missing).unwrap_err()).contains("missing local model"));
    assert_eq!(std::fs::read(&output).unwrap(), previous);

    let mut collapsed_dat = dat.clone();
    let first_record = b"Ledger\0\0";
    let position = dat
        .windows(first_record.len())
        .position(|w| w == first_record)
        .unwrap()
        + first_record.len()
        + 8;
    collapsed_dat[position..position + 4].copy_from_slice(&1.0e9_f32.to_le_bytes());
    collapsed_dat[position + 4..position + 8].copy_from_slice(&1.0e9_f32.to_le_bytes());
    let (_tmp, collapsed) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &collapsed_dat),
        ("Ledger.MOD", &model),
        ("Ghost.MOD", &ghost),
    ]);
    let error = format!("{:#}", bake(&collapsed).unwrap_err());
    assert!(error.contains("source-world collision triangle 0"));
    assert!(error.contains("owner terrain-direct-"));
    assert_eq!(std::fs::read(&output).unwrap(), previous);

    let preserve = |input| {
        bake_q16_archive_collision_with_profile_53rz(
            input,
            "Project.zon",
            &output,
            Q16CollisionSelection::TerrainAndDirectModels,
            CollisionGeometryProfile::LocalTriangles,
        )
        .unwrap()
    };
    assert_ne!(preserve(&path).bake_revision, report.bake_revision);
    let retained = preserve(&collapsed);
    assert!(retained
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == LOCAL_TRIANGLES_CAPABILITY));
    assert_eq!(retained.direct_models.unwrap().instanced_triangles, 2);
}

#[test]
fn q32_collision_glb_uses_working_seam_heights_and_omits_holes() {
    use eqoxide_asset_server::{
        eqg::terrain_source::bake_q32_archive_terrain_collision_53rz,
        static_collision::CollisionGeometryProfile,
    };

    let west = [99_999, 100_002];
    let east = [100_000, 100_002];
    let mut raw = dat(&[(east, 30., 0), (west, 10., 0x80)]);
    let east_flags = 12 + b"independent-header\0".len() + 4 + 12 + 3 * 1089 * 4;
    let hole = [7, 11];
    raw[east_flags + hole[1] * 32 + hole[0]] |= 1;
    let (tmp, archive_path) = archive(&[("Project.zon", PROJECT), ("Custom.dat", &raw)]);
    let output = tmp.path().join("q32.glb");
    let report = bake_q32_archive_terrain_collision_53rz(
        &archive_path,
        "Project.zon",
        &output,
        CollisionGeometryProfile::WorldF32,
    )
    .unwrap();
    assert_eq!(report.schema, "eqg-terrain-q32-v20-collision-inspection-v1");
    assert_eq!(report.collision_tiles, 2);
    assert_eq!(report.collision_triangles, 2 * (2 * 32 * 32 - 1));

    let (doc, buffers, _) = gltf::import(&output).unwrap();
    let mut meshes = doc.meshes();
    let west = meshes.next().unwrap().primitives().next().unwrap();
    let east = meshes.next().unwrap().primitives().next().unwrap();
    let reader = |p: gltf::Primitive<'_>| {
        let bindings = p.reader(|b| Some(&buffers[b.index()].0));
        (
            bindings.read_positions().unwrap().collect::<Vec<_>>(),
            bindings
                .read_indices()
                .unwrap()
                .into_u32()
                .collect::<Vec<_>>(),
        )
    };
    let (west, _) = reader(west);
    let (east, east_indices) = reader(east);
    assert_eq!(west.len(), 1089);
    assert_eq!(east.len(), 1089);
    assert_eq!(west[0], [-160., 10., -320.]);
    assert_eq!(west[32], [0., 30., -320.]);
    assert_eq!(west[32], east[0]);
    let row = hole[1] * 32;
    for (quad, indices) in east_indices.chunks_exact(6).enumerate() {
        let source_quad = quad + usize::from(quad >= row + hole[0]);
        let a = (source_quad / 32 * 33 + source_quad % 32) as u32;
        assert_eq!(indices.iter().copied().min(), Some(a));
        assert_eq!(indices.iter().copied().max(), Some(a + 34));
    }
}

#[test]
fn q32_collision_bakes_direct_model_instances_in_the_project_frame() {
    use eqoxide_asset_server::{
        eqg::terrain_source::bake_q32_archive_collision_53rz,
        static_collision::CollisionGeometryProfile,
    };

    let mut raw = dat(&[([100_000, 100_000], 5., 0)]);
    raw.truncate(raw.len() - 4 * 4);
    raw.extend(2u32.to_le_bytes());
    for (name, offset_x) in [("Ledger", 2.0_f32), ("LEDGER", 4.0_f32)] {
        raw.extend(name.bytes());
        raw.extend(b"\0variant\0");
        raw.extend(100_001_i32.to_le_bytes());
        raw.extend(99_998_i32.to_le_bytes());
        for value in [offset_x, 3., 4., 0., 0., 0., 2., 2., 2.] {
            raw.extend(value.to_le_bytes());
        }
        raw.push(0);
    }
    raw.extend([0; 3 * 4]);
    let mut model = authored_preview_cutout();
    let flag = model.len() - 44;
    model[flag..flag + 4].copy_from_slice(&1u32.to_le_bytes());
    let (temp, path) = archive(&[
        ("Project.zon", PROJECT),
        ("Custom.dat", &raw),
        ("Ledger.MOD", &model),
    ]);
    let output = temp.path().join("q32-direct.glb");
    let bake = |path, include_direct_models| {
        bake_q32_archive_collision_53rz(
            path,
            "Project.zon",
            &output,
            include_direct_models,
            CollisionGeometryProfile::WorldF32,
        )
    };
    let terrain = bake(&path, false).unwrap();
    let combined = bake(&path, true).unwrap();
    assert_ne!(terrain.bake_revision, combined.bake_revision);
    assert_eq!(combined.collision_triangles, 2048);
    let direct = combined.direct_models.unwrap();
    assert_eq!(direct.instances, 2);
    assert_eq!(direct.instanced_triangles, 2);
    assert_eq!(direct.models.len(), 1);
    assert_eq!(direct.models["Ledger.MOD"].excluded_by_flag, 1);

    let (doc, _, _) = gltf::import(&output).unwrap();
    assert_eq!(doc.meshes().len(), 2);
    let transforms: Vec<_> = doc
        .nodes()
        .filter(|node| node.mesh().is_some_and(|mesh| mesh.index() == 1))
        .map(|node| node.transform().matrix()[3])
        .collect();
    assert_eq!(transforms, [[162., 4., 317., 1.], [164., 4., 317., 1.]]);

    let previously_written = std::fs::read(&output).unwrap();
    let (_temp, missing) = archive(&[("Project.zon", PROJECT), ("Custom.dat", &raw)]);
    let error = bake(&missing, true).unwrap_err();
    assert!(format!("{error:#}").contains("missing local model"));
    assert_eq!(std::fs::read(&output).unwrap(), previously_written);
}

#[test]
fn q16_v20_collision_reuses_terrain_and_rigid_geometry() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            bake_q16_archive_collision_with_dat_version_53rz, Q16CollisionSelection, Q16DatVersion,
        },
        static_collision::{CollisionGeometryProfile, LOCAL_TRIANGLES_CAPABILITY},
    };

    let v21 = dat_v21_with_preview_placements([100_000, 100_000], &["Ledger"], b"Scene");
    let v20 = single_unmarked_q16_dat_v20(v21.clone());
    let model = authored_preview_cutout();
    let group = b"*BEGIN_OBJECTGROUP
*BEGIN_OBJECT *NAME ledger *POSITION 2 3 4 *ROTATION 0 0 0 *SCALE 2
*FILE LIT missing-light.lit *END_OBJECT *END_OBJECTGROUP";
    let fixture = |dat: &[u8]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", dat),
            ("Ledger.MOD", &model),
            ("Scene.TOG", group),
        ])
    };
    let (temp, path20) = fixture(&v20);
    let (_other, path21) = fixture(&v21);
    let output20 = temp.path().join("version20.glb");
    let output21 = temp.path().join("version21.glb");
    let bake = |input, output, version| {
        bake_q16_archive_collision_with_dat_version_53rz(
            input,
            "Project.zon",
            output,
            Q16CollisionSelection::TerrainWithDirectModelsAndGroups,
            CollisionGeometryProfile::LocalTriangles,
            version,
        )
    };
    let report20 = bake(&path20, &output20, Q16DatVersion::V20).unwrap();
    let report21 = bake(&path21, &output21, Q16DatVersion::V21).unwrap();
    assert_eq!(report20.terrain.dat_version, 20);
    assert_eq!(report20.collision_triangles, 510);
    assert_eq!(report20.collision_triangles, report21.collision_triangles);
    assert_ne!(report20.bake_revision, report21.bake_revision);
    assert_eq!(report20.direct_models.unwrap().instances, 1);
    assert_eq!(report20.object_groups.unwrap().children.instances, 1);
    assert!(report20
        .requirements
        .capabilities
        .iter()
        .any(|cap| cap == LOCAL_TRIANGLES_CAPABILITY));

    let (doc20, buffers20, _) = gltf::import(&output20).unwrap();
    let (doc21, buffers21, _) = gltf::import(&output21).unwrap();
    assert_eq!(doc20.meshes().len(), 2);
    assert_eq!(doc20.meshes().len(), doc21.meshes().len());
    assert_eq!(doc20.nodes().len(), 3);
    assert_eq!(doc20.nodes().len(), doc21.nodes().len());
    for (left, right) in doc20.meshes().zip(doc21.meshes()) {
        let left = left.primitives().next().unwrap();
        let right = right.primitives().next().unwrap();
        let left = left.reader(|buffer| Some(&buffers20[buffer.index()].0));
        let right = right.reader(|buffer| Some(&buffers21[buffer.index()].0));
        assert!(left
            .read_positions()
            .unwrap()
            .eq(right.read_positions().unwrap()));
        assert!(left
            .read_indices()
            .unwrap()
            .into_u32()
            .eq(right.read_indices().unwrap().into_u32()));
    }
    for (left, right) in doc20.nodes().zip(doc21.nodes()) {
        assert_eq!(left.transform().matrix(), right.transform().matrix());
    }
    let previous = std::fs::read(&output20).unwrap();
    let error = bake(&path21, &output20, Q16DatVersion::V20).unwrap_err();
    assert!(format!("{error:#}").contains("unsupported packed DAT version 21"));
    assert_eq!(std::fs::read(&output20).unwrap(), previous);
}

#[test]
fn q16_group_collision_reuses_direct_model_meshes_and_refuses_missing_groups() {
    use eqoxide_asset_server::eqg::terrain_source::{
        bake_q16_archive_collision_53rz, Q16CollisionSelection,
    };

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_preview_placements(tile, &["LEDGER"], b"Scene");
    let mut model = authored_preview_cutout();
    let first_flag = model.len() - 44;
    model[first_flag..first_flag + 4].copy_from_slice(&1u32.to_le_bytes());
    let group = b"*BEGIN_OBJECTGROUP
*BEGIN_OBJECT *NAME ledger *POSITION 2 3 4 *ROTATION 0 0 0 *SCALE 2
*FILE LIT missing-light.lit *END_OBJECT *END_OBJECTGROUP";
    let base: [(&str, &[u8]); 3] = [
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ledger.MOD", &model),
    ];
    let (tmp, path) = archive(&[base[0], base[1], base[2], ("Scene.TOG", group)]);
    let output = tmp.path().join("collision.glb");
    let bake = |input: &std::path::Path, selection| {
        bake_q16_archive_collision_53rz(input, "Project.zon", &output, selection)
    };
    let direct = bake(&path, Q16CollisionSelection::TerrainAndDirectModels).unwrap();
    assert!(direct.object_groups.is_none());
    let groups = bake(&path, Q16CollisionSelection::TerrainAndObjectGroups).unwrap();
    assert!(groups.direct_models.is_none());
    let combined = bake(
        &path,
        Q16CollisionSelection::TerrainWithDirectModelsAndGroups,
    )
    .unwrap();
    assert_ne!(direct.bake_revision, groups.bake_revision);
    assert_ne!(combined.bake_revision, direct.bake_revision);
    assert_ne!(combined.bake_revision, groups.bake_revision);
    let group_report = combined.object_groups.unwrap();
    assert_eq!(group_report.groups, 1);
    assert_eq!(group_report.children.instances, 1);
    assert_eq!(group_report.children.instanced_triangles, 1);
    let ledger = &group_report.children.models["Ledger.MOD"];
    assert_eq!(ledger.placements, 1);
    assert_eq!(ledger.excluded_by_flag, 1);
    assert_eq!(ledger.omitted_zero_area_triangles, 1);
    assert_eq!(combined.direct_models.unwrap().instanced_triangles, 1);

    let (doc, _, _) = gltf::import(&output).unwrap();
    assert_eq!(doc.meshes().len(), 2);
    let actors: Vec<_> = doc.nodes().skip(1).collect();
    assert_eq!(actors.len(), 2);
    assert!(actors.iter().all(|n| n.mesh().unwrap().index() == 1));
    assert_eq!(
        actors[1].transform().matrix(),
        [
            [2., 0., 0., 0.],
            [0., 2., 0., 0.],
            [0., 0., 2., 0.],
            [6., 6., -11., 1.]
        ]
    );

    let previous = std::fs::read(&output).unwrap();
    let (_tmp, missing) = archive(&base);
    let error = bake(&missing, Q16CollisionSelection::TerrainAndObjectGroups).unwrap_err();
    assert!(format!("{error:#}").contains("missing local TOG definition"));
    assert_eq!(std::fs::read(&output).unwrap(), previous);

    let invalid_role = std::str::from_utf8(group)
        .unwrap()
        .replace("*FILE LIT", "*FILE OTHER");
    let (_tmp, invalid) = archive(&[
        base[0],
        base[1],
        base[2],
        ("Scene.TOG", invalid_role.as_bytes()),
    ]);
    let error = bake(&invalid, Q16CollisionSelection::TerrainAndObjectGroups).unwrap_err();
    assert!(format!("{error:#}").contains("unsupported TOG FILE role"));
    assert_eq!(std::fs::read(&output).unwrap(), previous);
}

#[test]
fn q16_placement_preview_preserves_local_axes_and_shares_direct_and_group_meshes() {
    use eqoxide_asset_server::{
        eqg::terrain_source::{
            build_q16_archive_visual_preview_with_options_53rz, Q16PreviewOptions, Q16PreviewRegion,
        },
        static_scene::{write_static_visual_with_material_policy, StaticMaterialPolicy},
    };
    use glam::{Mat4, Vec3};

    let tile = [100_000, 100_000];
    let other = [100_001, 100_000];
    let mut dat = dat_v21_with_preview_placements(tile, &["Ledger", "LEDGER"], b"Scene");
    let off_tile = dat_v21_with_preview_placements(other, &["missing"], b"MissingGroup");
    let header_len = 12 + b"v21-header\0".len() + 4;
    dat[header_len - 4..header_len].copy_from_slice(&2u32.to_le_bytes());
    dat.extend(&off_tile[header_len..]);

    let model = authored_preview_cutout();

    let eco = ecosystem(&[("Ground", "cover.dds")]);
    let (tmp, path) = archive(&[
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ground.eco", eco.as_bytes()),
        ("cover.dds", &solid_bc1(0xffff)),
        ("dust.dds", &solid_bc1(0xffff)),
        ("wind.dds", b"bound terrain normal"),
        ("Ledger.MOD", &model),
        (
            "Scene.TOG",
            b"*BEGIN_OBJECTGROUP
*BEGIN_OBJECT *NAME ledger *POSITION 2 3 4 *ROTATION 0 0 0 *SCALE 1
*FILE LIT missing-light.lit *END_OBJECT *END_OBJECTGROUP",
        ),
        ("PAINT.DDS", &rgba32_dds(1, 1, &[[69, 123, 201, 173]])),
    ]);
    let bake = |tile, include_direct_models, include_object_groups| {
        build_q16_archive_visual_preview_with_options_53rz(
            &path,
            "Project.zon",
            Q16PreviewRegion {
                min: tile,
                max: tile,
            },
            33,
            Q16PreviewOptions {
                include_direct_models,
                include_object_groups,
                ..Default::default()
            },
        )
    };
    let terrain = bake(tile, false, false).unwrap();
    let preview = bake(tile, true, false).unwrap();
    assert_ne!(preview.bake_revision, terrain.bake_revision);
    assert!(serde_json::to_value(&terrain.stats)
        .unwrap()
        .get("direct_models")
        .is_none());
    assert_eq!(terrain.scene.meshes.len(), 1);
    assert_eq!(terrain.scene.instances.len(), 1);
    assert_eq!(preview.scene.meshes.len(), 2);
    assert_eq!(preview.scene.instances.len(), 3);
    assert!(preview.scene.instances[1..]
        .iter()
        .all(|i| i.mesh_index == 1));
    let stats = preview.stats.direct_models.as_ref().unwrap();
    assert_eq!((stats.models, stats.instances), (1, 2));
    assert_eq!((stats.unique_triangles, stats.instanced_triangles), (1, 2));
    assert_eq!(
        (
            stats.omitted_zero_area_triangles,
            stats.omitted_sentinel_triangles
        ),
        (1, 1)
    );

    let output = tmp.path().join("preview.glb");
    write_static_visual_with_material_policy(
        &preview.scene,
        &StaticMaterialPolicy::default(),
        &preview.bake_revision,
        &output,
    )
    .unwrap();
    let (doc, buffers, images) = gltf::import(&output).unwrap();
    let mesh = doc.meshes().nth(1).unwrap();
    let primitive = mesh.primitives().next().unwrap();
    let material = primitive.material();
    assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Mask);
    assert_eq!(material.alpha_cutoff(), Some(96. / 255.));
    assert_eq!(images[1].pixels, [69, 123, 201, 173]);
    let reader = primitive.reader(|b| Some(&buffers[b.index()].0));
    assert_eq!(
        reader
            .read_indices()
            .unwrap()
            .into_u32()
            .collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(reader.read_normals().unwrap().next(), Some([0., 1., 0.]));
    assert_eq!(
        reader.read_colors(0).unwrap().into_rgba_f32().next(),
        Some([1., 1., 1., 128. / 255.])
    );
    let point = Vec3::from_array(reader.read_positions().unwrap().next().unwrap());
    assert_eq!(point, Vec3::new(1., 3., -2.));
    let nodes: Vec<_> = doc
        .nodes()
        .filter(|n| n.mesh().is_some_and(|m| m.index() == 1))
        .collect();
    for (index, node) in nodes.iter().enumerate() {
        let matrix = Mat4::from_cols_array_2d(&node.transform().matrix());
        assert!(matrix
            .transform_point3(point)
            .abs_diff_eq(Vec3::new(70. + index as f32, 12., 65.), 1e-5));
    }
    assert_eq!(nodes.len(), 2);
    let error = bake(other, true, false).unwrap_err();
    assert!(format!("{error:#}").contains("missing local model"));
    assert!(bake(other, false, false).is_ok());

    let both = bake(tile, true, true).unwrap();
    assert_ne!(both.bake_revision, preview.bake_revision);
    assert_eq!(both.scene.meshes.len(), 2);
    assert_eq!(both.scene.instances.len(), 4);
    assert_eq!(both.scene.textures.len(), 2);
    assert!(both.scene.instances[1..]
        .iter()
        .all(|node| node.mesh_index == 1));
    assert_eq!(both.scene.instances[3].matrix[3], [6., 11., 6., 1.]);
    let groups = both.stats.object_groups.unwrap();
    assert_eq!(
        (
            groups.placements,
            groups.models,
            groups.instances,
            groups.new_meshes
        ),
        (1, 1, 1, 0)
    );
    assert_eq!(groups.missing_lighting_files, 1);
    assert_eq!(groups.instanced_triangles, 1);

    let grouped = bake(tile, false, true).unwrap();
    assert_eq!(grouped.scene.instances.len(), 2);
    assert_eq!(grouped.stats.object_groups.unwrap().new_meshes, 1);
    assert!(grouped.stats.direct_models.is_none());
    let error = bake(other, false, true).unwrap_err();
    assert!(format!("{error:#}").contains("missing local TOG definition"));
}

#[test]
fn tiled_group_placement_reports_native_child_offsets_and_euler_addition() {
    use eqoxide_asset_server::eqg::terrain_source::inspect_q16_archive_group_placements_53rz;
    use glam::{Mat4, Vec3};

    let tile = [100_000, 100_000];
    let mut dat = dat_v21(&[(tile, None)]);
    dat.truncate(dat.len() - 4);
    dat.extend(3u32.to_le_bytes());
    for name in [b"GroupA".as_slice(), b"GROUPA", b"Missing"] {
        dat.extend(name);
        dat.push(0);
        for word in [100_002i32, 99_999] {
            dat.extend(word.to_le_bytes());
        }
        for word in [10.0f32, 20., 7., 90., 0., 90.5, 2., 2., 2., -4.] {
            dat.extend(word.to_le_bytes());
        }
    }
    let group = b"*BEGIN_OBJECTGROUP
*BEGIN_OBJECT *NAME post *POSITION 1 2 3 *ROTATION 0 90 0 *SCALE 0.5
*FILE MOD post.mod *FILE LIT post.lit
*END_OBJECT *END_OBJECTGROUP";
    let fixture = |group: &[u8]| {
        archive(&[
            ("Project.zon", PROJECT_Q16),
            ("Custom.dat", &dat),
            ("gRouPA.TOG", group),
            ("Post.MOD", b"opaque geometry"),
        ])
    };
    let (_tmp, path) = fixture(group);
    let report = inspect_q16_archive_group_placements_53rz(&path, "Project.zon").unwrap();
    let [group] = report.definitions.as_slice() else {
        panic!("expected one shared definition")
    };
    assert_eq!(group.member, "gRouPA.TOG");
    let [object] = group.objects.as_slice() else {
        panic!("expected one child definition")
    };
    assert_eq!(object.files[0].local_member.as_deref(), Some("Post.MOD"));
    assert!(object.files[1].local_member.is_none());
    let [first, second, missing] = report.group_placements.as_slice() else {
        panic!("expected all placements in source order")
    };
    for placed in [first, second] {
        assert_eq!(placed.containing_tile, tile);
        assert_eq!(placed.anchor_tile, [100_002, 99_999]);
        assert_eq!(placed.definition, Some(0));
        assert_eq!(placed.position, [138., -44., 7.]);
        assert_eq!(placed.vertical_offset_per_scale, -4.);
        let [child] = placed.children.as_slice() else {
            panic!("expected one child transform")
        };
        assert_eq!(child.angles_degrees, [90., 90., 90.5]);
        assert_eq!(child.scale, 1.);
        let m = Mat4::from_cols_array_2d(&child.actor_to_source_world);
        assert!(m
            .transform_point3(Vec3::ZERO)
            .abs_diff_eq(Vec3::new(144., -42., 3.), 1e-5));
        assert!(m.transform_vector3(Vec3::X).abs_diff_eq(Vec3::Z, 1e-5));
        let (sin, cos) = 0.5f32.to_radians().sin_cos();
        assert!(m
            .transform_vector3(Vec3::Y)
            .abs_diff_eq(Vec3::new(sin, -cos, 0.), 1e-5));
        assert!(m
            .transform_vector3(Vec3::Z)
            .abs_diff_eq(Vec3::new(cos, sin, 0.), 1e-5));
    }
    assert!(missing.definition.is_none() && missing.children.is_empty());

    let (_tmp, bad) = fixture(
        b"*BEGIN_OBJECTGROUP
*BEGIN_OBJECT *NAME post *POSITION 1 2 3 *ROTATION 0 90 0 *SCALE -0.5
*FILE MOD post.mod *END_OBJECT *END_OBJECTGROUP",
    );
    let error = inspect_q16_archive_group_placements_53rz(&bad, "Project.zon").unwrap_err();
    let error = format!("{error:#}");
    assert!(error.contains("DAT byte") && error.contains("TOG object at byte"));
    assert!(error.contains("scale must be positive"));
}

#[test]
fn tiled_model_textures_use_only_explicit_supplemental_members() {
    use eqoxide_asset_server::eqg::terrain_source::{
        build_q16_archive_visual_preview_with_options_53rz, Q16ModelTextureProvider,
        Q16PreviewOptions, Q16PreviewRegion,
    };
    use std::path::Path;

    let tile = [100_000, 100_000];
    let dat = dat_v21_with_preview_placements(tile, &["Ledger"], b"Ignored");
    let eco = ecosystem(&[("Ground", "cover.dds")]);
    let model = authored_preview_cutout();
    let cover = solid_bc1(0xffff);
    let a = rgba32_dds(1, 1, &[[69, 123, 201, 173]]);
    let b = rgba32_dds(1, 1, &[[32, 45, 56, 67]]);
    let mut members: Vec<(&str, &[u8])> = vec![
        ("Project.zon", PROJECT_Q16),
        ("Custom.dat", &dat),
        ("Ground.eco", eco.as_bytes()),
        ("cover.dds", &cover),
        ("dust.dds", &cover),
        ("wind.dds", b"bound terrain normal"),
        ("Ledger.MOD", &model),
    ];
    let (_zone, missing) = archive(&members);
    members.push(("paint.dds", &a));
    let (_zone, local) = archive(&members);
    let (_first, first) = archive(&[("PAINT.DDS", &a), ("unused.dds", &a)]);
    let (_second, second) = archive(&[("PAINT.DDS", &b)]);
    let config = |path: &Path, names: &[&str]| Q16ModelTextureProvider {
        archive: path.to_owned(),
        members: names.iter().map(|name| name.to_string()).collect(),
    };
    let bake = |path: &Path, provider: Option<&Q16ModelTextureProvider>| {
        build_q16_archive_visual_preview_with_options_53rz(
            path,
            "Project.zon",
            Q16PreviewRegion {
                min: tile,
                max: tile,
            },
            33,
            Q16PreviewOptions {
                include_direct_models: true,
                model_texture_provider: provider,
                ..Default::default()
            },
        )
    };
    for provider in [None, Some(&config(&first, &["unused.dds"]))] {
        let error = bake(&missing, provider).unwrap_err();
        assert!(format!("{error:#}").contains("missing archive member \"paint.dds\""));
    }

    let first_used = bake(&missing, Some(&config(&first, &["paint.dds"]))).unwrap();
    let second_used = bake(&missing, Some(&config(&second, &["PAINT.DDS"]))).unwrap();
    assert_ne!(first_used.bake_revision, second_used.bake_revision);
    for (result, path, pixels) in [
        (&first_used, &first, [69, 123, 201, 173]),
        (&second_used, &second, [32, 45, 56, 67]),
    ] {
        assert_eq!(result.scene.textures[1].name, "PAINT.DDS");
        let image = image::load_from_memory(&result.scene.textures[1].png_bytes)
            .unwrap()
            .into_rgba8();
        assert_eq!(image.get_pixel(0, 0).0, pixels);
        let provider = result.stats.model_texture_provider.as_ref().unwrap();
        assert_eq!(provider.members, ["PAINT.DDS"]);
        assert_eq!(
            provider.archive_blake3,
            blake3::hash(&std::fs::read(path).unwrap())
                .to_hex()
                .to_string()
        );
    }

    let same = bake(
        &missing,
        Some(&config(&first, &["unused.dds", "PaiNT.DdS"])),
    )
    .unwrap();
    assert_eq!(same.bake_revision, first_used.bake_revision);
    assert_eq!(
        serde_json::to_value(&same.stats).unwrap(),
        serde_json::to_value(&first_used.stats).unwrap()
    );

    let local_only = bake(&local, None).unwrap();
    let unused = bake(&local, Some(&config(&first, &["unused.dds"]))).unwrap();
    assert!(unused.stats.model_texture_provider.is_none());
    assert_eq!(unused.bake_revision, local_only.bake_revision);
    let error = bake(&local, Some(&config(&first, &["PAINT.DDS"]))).unwrap_err();
    assert!(format!("{error:#}").contains("would override local member"));
}

#[test]
fn whole_q16_preview_uses_dat_bounds_and_preserves_region_budgets() {
    use eqoxide_asset_server::eqg::terrain_source::{
        bake_q16_archive_partitioned_scene_package_53rz,
        build_q16_archive_visual_preview_for_selection_53rz,
        build_q16_archive_visual_preview_with_options_53rz, Q16PreviewOptions, Q16PreviewRegion,
        Q16PreviewSelection,
    };

    let project = std::str::from_utf8(PROJECT_Q16)
        .unwrap()
        .replace("*MAX_EXTENTS 128 128", "*MAX_EXTENTS 4096 4096");
    let eco = ecosystem(&[("Ground", "cover.dds")]);
    let cover = solid_bc1(0xffff);
    // A sparse set deliberately leaves gaps inside the DAT bounds.
    let mut tiles: Vec<_> = (0..128)
        .map(|i| ([100_000 + 2 * (i / 16), 100_000 + 2 * (i % 16)], None))
        .collect();
    tiles.reverse();
    let fixture = |tiles: &[([i32; 2], Option<[u32; 4]>)]| {
        let dat = dat_v21_with_layers(tiles, &["Ground"]);
        archive(&[
            ("Project.zon", project.as_bytes()),
            ("Custom.dat", &dat),
            ("Ground.eco", eco.as_bytes()),
            ("cover.dds", &cover),
            ("dust.dds", &cover),
            ("wind.dds", b"bound terrain normal"),
        ])
    };
    let (_one, path) = fixture(&tiles);
    let whole = |path: &std::path::Path, side| {
        build_q16_archive_visual_preview_for_selection_53rz(
            path,
            "Project.zon",
            Q16PreviewSelection::WholeProject,
            side,
            Q16PreviewOptions::default(),
        )
    };
    let bounds = Q16PreviewRegion {
        min: [100_000, 100_000],
        max: [100_014, 100_030],
    };
    let all = whole(&path, 17).unwrap();
    let region = build_q16_archive_visual_preview_with_options_53rz(
        &path,
        "Project.zon",
        bounds,
        17,
        Q16PreviewOptions::default(),
    )
    .unwrap();
    assert_eq!(all.stats.emitted_tiles, 128);
    assert_eq!(all.scene.meshes.len(), 128);
    assert_eq!(all.bake_revision, region.bake_revision);
    assert_eq!(
        serde_json::to_value(&all.stats).unwrap(),
        serde_json::to_value(&region.stats).unwrap()
    );

    let err = whole(&path, 65).unwrap_err();
    assert!(format!("{err:#}").contains("terrain preview texel budget exceeded"));
    tiles.push(([100_016, 100_000], None));
    let (temp, path) = fixture(&tiles);
    let err = whole(&path, 17).unwrap_err();
    assert!(format!("{err:#}").contains("terrain preview tile budget exceeded"));
    let store = temp.path().join("offline");
    let partitioned = |side| {
        bake_q16_archive_partitioned_scene_package_53rz(
            &path,
            "Project.zon",
            "authored",
            side,
            Q16PreviewOptions::default(),
            &store,
        )
    };
    let package = partitioned(17).unwrap();
    assert_bound_package(&store, &package);
    assert_eq!(package.visual.emitted_tiles, 129);
    assert_eq!(package.collision.collision_tiles, 129);
    assert_eq!(package.visual.terrain_batches.len(), 2);
    assert!(partitioned(100)
        .unwrap_err()
        .to_string()
        .contains("whole-project terrain texel budget exceeded"));

    let larger_tiles: Vec<_> = (0..513)
        .map(|i| ([100_000 + i / 24, 100_000 + i % 24], None))
        .collect();
    let (temp, path) = fixture(&larger_tiles);
    let store = temp.path().join("offline");
    let package = bake_q16_archive_partitioned_scene_package_53rz(
        &path,
        "Project.zon",
        "authored",
        17,
        Q16PreviewOptions::default(),
        &store,
    )
    .unwrap();
    assert_bound_package(&store, &package);
    assert_eq!(package.visual.emitted_tiles, 513);
    assert_eq!(package.collision.collision_tiles, 513);
}
