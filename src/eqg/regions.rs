//! Source-frame inspection of the oriented boxes in binary EQGZ area records.
use glam::{DMat4, DVec3};
use serde::Serialize;

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(super) enum RegionGeometry {
    OrientedBox {
        source_from_normalized_box: [[f64; 4]; 4],
    },
    UnsupportedName,
    NonfiniteTransform,
    ZeroHalfExtent,
    RotationOutOfRange,
}

pub(super) fn inspect(name: &[u8], data: [u32; 9]) -> RegionGeometry {
    // These two area families use the record transform directly.
    if !name.starts_with(b"AWT") && !name.starts_with(b"ATP") {
        return RegionGeometry::UnsupportedName;
    }

    let [x, y, z, yaw, pitch, roll, half_x, half_y, half_z] =
        data.map(|word| f64::from(f32::from_bits(word)));
    if ![x, y, z, yaw, pitch, roll, half_x, half_y, half_z]
        .iter()
        .all(|value| value.is_finite())
    {
        return RegionGeometry::NonfiniteTransform;
    }
    if [half_x, half_y, half_z].contains(&0.) {
        return RegionGeometry::ZeroHalfExtent;
    }

    let rotation = [yaw, -pitch, roll];
    let angle_index_range = f64::from(i32::MIN)..=f64::from(i32::MAX);
    if !rotation
        .iter()
        .all(|angle| angle_index_range.contains(angle))
    {
        return RegionGeometry::RotationOutOfRange;
    }
    let [yaw, pitch, roll] = rotation
        .map(|angle| f64::from((angle as i32).rem_euclid(512)) * std::f64::consts::TAU / 512.);

    // The center maps from [0, 0, 0] and the faces from -1 and 1 along
    // each normalized axis. Preserve the signs of the source half-extents.
    let source_from_normalized_box = DMat4::from_translation(DVec3::new(x, y, z))
        * DMat4::from_rotation_z(yaw)
        * DMat4::from_rotation_y(pitch)
        * DMat4::from_rotation_x(roll)
        * DMat4::from_scale(DVec3::new(half_x, half_y, half_z));
    RegionGeometry::OrientedBox {
        source_from_normalized_box: source_from_normalized_box.to_cols_array_2d(),
    }
}
