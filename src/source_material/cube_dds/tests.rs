use super::*;
use crate::source_material::decode_static_texture;

fn set(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

// Each source block has a different green endpoint and mixed selectors. Compute
// expected virtual pixels directly from their coordinates, independently of DDS layout.
fn fixture() -> (Vec<u8>, blake3::Hash) {
    let mut b = vec![0; 128];
    b[..4].copy_from_slice(b"DDS ");
    for (off, v) in [
        (4, 124),
        (8, 6),
        (12, 5),
        (16, 5),
        (20, u32::MAX),
        (24, 1),
        (28, 3),
        (76, 32),
        (80, 5),
        (88, 32),
        (92, u32::MAX),
        (112, 0xfe00),
    ] {
        set(&mut b, off, v);
    }
    b[84..88].copy_from_slice(b"DXT1");
    let mut oracle = blake3::Hasher::new();
    oracle.update(b"eqoxide-dds-bc1-cube-validation-rgba8-v1\0");
    for face in 0..6u8 {
        for (mip, side) in [5u32, 2, 1].into_iter().enumerate() {
            let blocks = side.div_ceil(4);
            let green = |block: u32| 1 + u32::from(face) * 8 + mip as u32 * 2 + block;
            for block in 0..blocks * blocks {
                b.extend(0u16.to_le_bytes());
                b.extend(((green(block) << 5) as u16).to_le_bytes());
                b.extend(0x93_4e_39_e4u32.to_le_bytes());
            }
            oracle.update(&[face]);
            for n in [mip as u32, side, side] {
                oracle.update(&n.to_le_bytes());
            }
            for y in 0..side {
                for x in 0..side {
                    let g = (green(y / 4 * blocks + x / 4) * 255 / 63) as u8;
                    let selector = (x + y) % 4;
                    let rgba = match selector {
                        0 => [0, 0, 0, 255],
                        1 => [0, g, 0, 255],
                        2 => [0, g.div_ceil(2), 0, 255],
                        _ => [0, 0, 0, 0],
                    };
                    oracle.update(&rgba);
                }
            }
        }
    }
    (b, oracle.finalize())
}

#[test]
fn decodes_all_faces_and_virtual_mips_with_exact_work() {
    let (b, expected) = fixture();
    assert_eq!(b.len(), 416);
    let limits = CubeValidationLimits {
        max_encoded_bytes: 416,
        max_face_dimension: 5,
        max_validation_work_bytes: 4608,
    };
    let r = validate_static_bc1_cube(&b, &limits).unwrap();
    assert_eq!(r.face_dimension(), 5);
    assert_eq!(r.mip_levels(), 3);
    assert_eq!(r.validated_subresources(), 18);
    assert_eq!(r.validation_work_bytes(), 4608);
    assert_eq!(r.validation_rgba8_blake3(), expected);
    assert!(decode_static_texture("cube", &b, TextureDecodePolicy::PreserveRgba).is_err());
    let mut padding = b.clone();
    // Last selector in the bottom-right physical block lies beyond both virtual axes.
    padding[128 + 31] ^= 0xc0;
    assert_ne!(blake3::hash(&b), blake3::hash(&padding));
    assert_eq!(
        validate_static_bc1_cube(&padding, &limits)
            .unwrap()
            .validation_rgba8_blake3(),
        expected
    );
    for l in [
        CubeValidationLimits {
            max_encoded_bytes: 415,
            ..limits
        },
        CubeValidationLimits {
            max_face_dimension: 4,
            ..limits
        },
        CubeValidationLimits {
            max_validation_work_bytes: 4607,
            ..limits
        },
    ] {
        assert!(validate_static_bc1_cube(&b, &l).is_err());
    }
}

#[test]
fn complete_cube_header_shape_codec_and_payload_are_required() {
    let (b, _) = fixture();
    let l = CubeValidationLimits::default();
    for (off, v) in [
        (0, 0),
        (4, 123),
        (8, 2),
        (8, 4),
        (8, 0x800006),
        (12, 0),
        (16, 6),
        (12, 8193),
        (24, 2),
        (28, 4),
        (28, u32::MAX),
        (76, 31),
        (80, 0x41),
        (80, 6),
        (84, u32::from_le_bytes(*b"DX10")),
        (84, u32::from_le_bytes(*b"DXT5")),
        (112, 0),
        (112, 0xfc00),
        (112, 0x7e00),
        (112, 0x20fe00),
        (112, 0xfe01),
    ] {
        let mut bad = b.clone();
        set(&mut bad, off, v);
        assert!(
            validate_static_bc1_cube(&bad, &l).is_err(),
            "offset {off} value {v}"
        );
    }
    for n in [0, 4, 112, 127, 128, 175, 415] {
        assert!(validate_static_bc1_cube(&b[..n], &l).is_err());
    }
    let mut suffix = b.clone();
    suffix.push(0);
    assert!(validate_static_bc1_cube(&suffix, &l).is_err());
    for mips in [0, 1, 2] {
        let mut partial = b[..128].to_vec();
        set(&mut partial, 28, mips);
        set(&mut partial, 80, 4);
        for chain in b[128..].chunks_exact(48) {
            partial.extend(&chain[..if mips == 2 { 40 } else { 32 }]);
        }
        let r = validate_static_bc1_cube(&partial, &l).unwrap();
        assert_eq!(r.mip_levels(), mips.max(1));
    }
}

#[test]
fn raised_cube_validation_limits_name_each_field() {
    let (b, _) = fixture();
    let l = CubeValidationLimits::default();
    for (field, raised) in [
        (
            "max_encoded_bytes",
            CubeValidationLimits {
                max_encoded_bytes: l.max_encoded_bytes + 1,
                ..l
            },
        ),
        (
            "max_face_dimension",
            CubeValidationLimits {
                max_face_dimension: l.max_face_dimension + 1,
                ..l
            },
        ),
        (
            "max_validation_work_bytes",
            CubeValidationLimits {
                max_validation_work_bytes: l.max_validation_work_bytes + 1,
                ..l
            },
        ),
    ] {
        let err = validate_static_bc1_cube(&b, &raised).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("cube validation limit {field} exceeds implementation maximum")
        );
    }
}
