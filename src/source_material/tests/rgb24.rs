use super::*;

fn put(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn bgr24() -> Vec<u8> {
    let mut data = vec![0; 128];
    data[..4].copy_from_slice(b"DDS ");
    for (offset, value) in [
        (4, 124),
        (8, 0x81007),
        (12, 2),
        (16, 3),
        (20, 18),
        (76, 32),
        (80, 0x40),
        (88, 24),
        (92, 0xff0000),
        (96, 0xff00),
        (100, 0xff),
        (108, 0x1000),
    ] {
        put(&mut data, offset, value);
    }
    data.extend_from_slice(&[
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 20, 30, 40, 50, 60, 70, 80, 90,
    ]);
    data
}

#[test]
fn decodes_tight_bgr24_rows_to_opaque_rgba8() {
    let data = bgr24();
    let expected = [
        3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 30, 20, 10, 255, 60, 50, 40, 255, 90, 80, 70, 255,
    ];
    for policy in [
        TextureDecodePolicy::PreserveRgba,
        TextureDecodePolicy::PaletteIndexZero,
    ] {
        let normalized = decode_static_texture("bgr24", &data, policy).unwrap();
        assert_eq!(&normalized.png_bytes[24..26], &[8, 6]);
        let rgba = image::load_from_memory(&normalized.png_bytes).unwrap();
        let rgba = rgba.as_rgba8().unwrap();
        assert_eq!(rgba.dimensions(), (3, 2));
        assert_eq!(rgba.as_raw(), &expected);
    }
    assert!(crate::convert::encode_texture_png(&data, AlphaMode::Opaque, "bgr24").is_err());
}

fn refuses(data: &[u8], reason: &str) {
    let error =
        decode_static_texture("bgr24", data, TextureDecodePolicy::PreserveRgba).unwrap_err();
    assert!(format!("{error:#}").contains(reason), "{error:#}");
}

#[test]
fn rejects_inexact_bgr24_size_metadata_and_non_2d_layouts() {
    let data = bgr24();
    for (offset, value, reason) in [
        (8, 0x8100f, "layout"),
        (8, 0x1007, "layout"),
        (8, 0x881007, "layout"),
        (20, 9, "linear size"),
        (20, 19, "linear size"),
        (24, 1, "layout"),
        (28, 2, "layout"),
        (80, 0x41, "pixel metadata"),
        (84, 1, "pixel metadata"),
        (92, 0xff, "pixel metadata"),
        (96, 0xff0000, "pixel metadata"),
        (100, 0xff00, "pixel metadata"),
        (104, 0xff000000, "pixel metadata"),
        (108, 0x401008, "layout"),
        (112, 0x200, "layout"),
        (112, 0x400, "layout"),
        (112, 0x200000, "layout"),
        (116, 1, "layout"),
        (120, 1, "layout"),
        (12, 0, "empty"),
        (16, 8193, "dimensions"),
    ] {
        let mut modified = data.clone();
        put(&mut modified, offset, value);
        refuses(&modified, reason);
    }
    refuses(&data[..127], "truncated DDS header");
    refuses(&data[..data.len() - 1], "payload");
    let mut extra = data;
    extra.push(0);
    refuses(&extra, "payload");
}

#[test]
fn bounds_rgba_allocation_even_when_encoded_bgr_size_fits() {
    let mut data = bgr24();
    put(&mut data, 16, 8192);
    put(&mut data, 12, 2049);
    put(&mut data, 20, 8192 * 2049 * 3);
    refuses(&data, "RGBA allocation exceeds static limit");
}

#[test]
fn compressed_dds_ignores_unused_24_bit_count() {
    for dx10 in [false, true] {
        let baseline = compressed_dds(1, dx10);
        let mut modified = baseline.clone();
        put(&mut modified, 88, 24);
        let normalize = |data: &[u8]| {
            decode_static_texture("bc1", data, TextureDecodePolicy::PreserveRgba)
                .unwrap()
                .png_bytes
        };
        assert_eq!(normalize(&modified), normalize(&baseline));
    }
}
