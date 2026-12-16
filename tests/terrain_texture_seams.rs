use eqoxide_asset_server::{
    source_material::coverage::{bake_base_color_with_resampled_coverage, CoverageLayer},
    static_scene::{
        write_static_visual_with_material_policy, StaticAlphaMode, StaticInstance, StaticMaterial,
        StaticMaterialPolicy, StaticMesh, StaticPrimitive, StaticScene, StaticTexture,
    },
};
use glam::Mat4;
use image::{GrayImage, ImageBuffer, Luma, Rgb, RgbImage};
use std::path::Path;

const TILE_UNITS: u32 = 4;
const TEXELS: u32 = TILE_UNITS + 1;
const MASK_STEPS: u32 = 2;
const REVISION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn bake_texture(first_tile: u32, tiles: u32, first_mask_override: Option<u8>) -> StaticTexture {
    let width = tiles * TILE_UNITS + 1;
    let base = RgbImage::from_fn(width, TEXELS, |x, y| {
        let world_x = first_tile * TILE_UNITS + x;
        // The repeat period intentionally differs from the tile width.
        let value = [32, 84, 127][((world_x + y) % 3) as usize];
        Rgb([value, value / 2, 90])
    });
    let overlay = RgbImage::from_pixel(width, TEXELS, Rgb([255, 180, 42]));
    let mask = GrayImage::from_fn(tiles * MASK_STEPS + 1, MASK_STEPS + 1, |x, y| {
        let world_x = first_tile * MASK_STEPS + x;
        let value = [0, 0, 128, 255, 255][world_x as usize];
        let value = if x == 0 {
            first_mask_override.unwrap_or(value)
        } else {
            value
        };
        Luma([value.saturating_sub((y * 8) as u8)])
    });
    bake_base_color_with_resampled_coverage(
        format!("terrain texture {first_tile}"),
        &base,
        &[CoverageLayer {
            color: &overlay,
            coverage: &mask,
        }],
    )
    .unwrap()
}

fn tile_mesh(tile: usize, material_index: usize, texture_origin: u32, width: u32) -> StaticMesh {
    let positions: Vec<_> = (0..3)
        .flat_map(|y| {
            (0..3).map(move |x| {
                let world_x = tile as f32 * TILE_UNITS as f32 + 2. * x as f32;
                [world_x, 2. * y as f32, 0.]
            })
        })
        .collect();
    let uvs = positions
        .iter()
        .map(|[x, y, _]| {
            [
                (x - texture_origin as f32 + 0.5) / width as f32,
                (y + 0.5) / TEXELS as f32,
            ]
        })
        .collect();
    let mut indices = Vec::new();
    for corner in [0u32, 1, 3, 4] {
        // The left tile has a hole touching the seam. Sample the upper edge pair.
        if tile == 0 && corner == 1 {
            continue;
        }
        indices.extend([
            corner,
            corner + 1,
            corner + 4,
            corner,
            corner + 4,
            corner + 3,
        ]);
    }
    StaticMesh {
        name: format!("terrain tile {tile}"),
        positions,
        normals: vec![[0., 0., 1.]; 9],
        uvs,
        primitives: vec![StaticPrimitive {
            indices,
            material_index,
            colors: None,
        }],
    }
}

fn write_fixture(path: &Path, shared: bool, right_mask_override: Option<u8>) {
    assert!(!shared || right_mask_override.is_none());
    let textures = if shared {
        vec![bake_texture(0, 2, None)]
    } else {
        vec![
            bake_texture(0, 1, None),
            bake_texture(1, 1, right_mask_override),
        ]
    };
    let materials = (0..textures.len())
        .map(|i| StaticMaterial {
            name: format!("terrain material {i}"),
            base_color: [1.; 4],
            texture_index: Some(i),
            alpha_mode: StaticAlphaMode::Opaque,
            double_sided: false,
        })
        .collect();
    let meshes = (0..2)
        .map(|i| {
            if shared {
                tile_mesh(i, 0, 0, 2 * TILE_UNITS + 1)
            } else {
                tile_mesh(i, i, i as u32 * TILE_UNITS, TEXELS)
            }
        })
        .collect();
    let instances = (0..2)
        .map(|mesh_index| StaticInstance {
            mesh_index,
            matrix: Mat4::IDENTITY.to_cols_array_2d(),
        })
        .collect();
    write_static_visual_with_material_policy(
        &StaticScene {
            meshes,
            instances,
            materials,
            textures,
        },
        &StaticMaterialPolicy::default(),
        REVISION,
        path,
    )
    .unwrap();
}

type LinearRgbImage = ImageBuffer<Rgb<f32>, Vec<f32>>;

struct DecodedTile {
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
    uv_corners: [[f32; 2]; 2],
    source: usize,
    base: LinearRgbImage,
    first_mip: LinearRgbImage,
}

impl DecodedTile {
    fn sample(&self, world_x: f32, world_y: f32, use_mip: bool) -> [f32; 3] {
        let [[u0, v0], [u1, v1]] = self.uv_corners;
        let u = u0 + (u1 - u0) * (world_x - self.positions[0][0]) / TILE_UNITS as f32;
        let v = v0 + (v1 - v0) * world_y / TILE_UNITS as f32;
        let image = if use_mip { &self.first_mip } else { &self.base };
        let x = u * image.width() as f32 - 0.5;
        let y = v * image.height() as f32 - 0.5;
        let sample = |dx: i32, dy: i32| {
            let ix = (x.floor() as i32 + dx).rem_euclid(image.width() as i32);
            let iy = (y.floor() as i32 + dy).rem_euclid(image.height() as i32);
            image.get_pixel(ix as u32, iy as u32).0
        };
        let [a, b, c, d] = [sample(0, 0), sample(1, 0), sample(0, 1), sample(1, 1)];
        let (tx, ty) = (x - x.floor(), y - y.floor());
        std::array::from_fn(|i| {
            (a[i] * (1. - tx) + b[i] * tx) * (1. - ty) + (c[i] * (1. - tx) + d[i] * tx) * ty
        })
    }
}

fn import_fixture(path: &Path) -> Vec<DecodedTile> {
    let (doc, buffers, images) = gltf::import(path).unwrap();
    doc.meshes()
        .map(|mesh| {
            let primitive = mesh.primitives().next().unwrap();
            let pbr = primitive.material().pbr_metallic_roughness();
            assert_eq!(pbr.base_color_factor(), [1.; 4]);
            assert_eq!(pbr.metallic_factor(), 0.);
            assert_eq!(pbr.roughness_factor(), 1.);
            let texture = pbr.base_color_texture().unwrap();
            assert_eq!(texture.tex_coord(), 0);
            let texture = texture.texture();
            let sampler = texture.sampler();
            assert_eq!(sampler.wrap_s(), gltf::texture::WrappingMode::Repeat);
            assert_eq!(sampler.wrap_t(), gltf::texture::WrappingMode::Repeat);
            let source = texture.source().index();
            let image = &images[source];
            let stride = match image.format {
                gltf::image::Format::R8G8B8 => 3,
                gltf::image::Format::R8G8B8A8 => 4,
                other => panic!("unexpected base-color format {other:?}"),
            };
            let pixels = image.pixels.chunks_exact(stride).flat_map(|pixel| {
                assert_eq!(pixel.get(3).copied().unwrap_or(255), 255);
                pixel[..3].iter().copied().map(|byte| {
                    let s = f32::from(byte) / 255.;
                    if s <= 0.04045 {
                        s / 12.92
                    } else {
                        ((s + 0.055) / 1.055).powf(2.4)
                    }
                })
            });
            let base = ImageBuffer::from_raw(image.width, image.height, pixels.collect()).unwrap();
            // A deterministic CPU mip model. Viewers choose how to build their mip chains.
            let first_mip = image::imageops::resize(
                &base,
                image.width / 2,
                image.height / 2,
                image::imageops::FilterType::Triangle,
            );
            let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
            let positions: Vec<_> = reader.read_positions().unwrap().collect();
            let uvs: Vec<_> = reader.read_tex_coords(0).unwrap().into_f32().collect();
            assert_eq!(uvs.len(), 9);
            for ([x, _, z], [u, v]) in positions.iter().zip(&uvs) {
                let expected_u = uvs[0][0] + (x - positions[0][0]) / image.width as f32;
                let expected_v = (-z + 0.5) / image.height as f32;
                assert!((u - expected_u).abs() < 1e-6 && (v - expected_v).abs() < 1e-6);
            }
            DecodedTile {
                positions,
                indices: reader.read_indices().unwrap().into_u32().collect(),
                uv_corners: [uvs[0], uvs[8]],
                source,
                base,
                first_mip,
            }
        })
        .collect()
}

fn color_difference(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max)
}

#[test]
fn one_texture_keeps_a_matched_terrain_boundary_continuous_when_minified() {
    let dir = tempfile::tempdir().unwrap();
    let independent_path = dir.path().join("independent.glb");
    let shared_path = dir.path().join("shared.glb");
    write_fixture(&independent_path, false, None);
    write_fixture(&shared_path, true, None);
    let independent = import_fixture(&independent_path);
    let shared = import_fixture(&shared_path);
    assert_eq!(independent.len(), 2);
    assert_eq!(shared.len(), 2);
    assert_eq!([independent[0].source, independent[1].source], [0, 1]);
    assert_eq!([shared[0].source, shared[1].source], [0, 0]);
    assert_eq!(
        shared[0].indices,
        [0, 1, 4, 0, 4, 3, 3, 4, 7, 3, 7, 6, 4, 5, 8, 4, 8, 7]
    );
    for (i, (separate, joined)) in independent.iter().zip(&shared).enumerate() {
        assert_eq!(separate.positions, joined.positions);
        assert_eq!(separate.indices, joined.indices);
        assert_eq!(joined.indices.len(), if i == 0 { 18 } else { 24 });
        // Check the texel centers and bilinear samples between centers next to the edge.
        for y in [2.5, 3., 4.] {
            for dx in [0., 0.125, 0.5, 1.] {
                let x = if i == 0 { 4. - dx } else { 4. + dx };
                assert!(
                    color_difference(separate.sample(x, y, false), joined.sample(x, y, false))
                        < 1e-6
                );
            }
        }
    }
    let boundary_difference = |tiles: &[DecodedTile], mip| {
        color_difference(tiles[0].sample(4., 3., mip), tiles[1].sample(4., 3., mip))
    };
    assert!(boundary_difference(&independent, false) < 1e-6);
    assert!(boundary_difference(&shared, false) < 1e-6);
    let independent_mip_delta = boundary_difference(&independent, true);
    eprintln!("independent first-mip edge difference: {independent_mip_delta:.6}");
    assert!(independent_mip_delta > 0.1, "{independent_mip_delta}");
    assert!(boundary_difference(&shared, true) < 1e-6);
    let near = shared[0].sample(3.875, 3., true);
    let far = shared[1].sample(4.125, 3., true);
    let edge = shared[0].sample(4., 3., true);
    let midpoint = std::array::from_fn(|i| (near[i] + far[i]) * 0.5);
    assert!(color_difference(near, far) > 0.01);
    assert!(color_difference(edge, midpoint) < 1e-6);
}

#[test]
fn differing_authored_masks_can_make_a_boundary_discontinuous_before_mip_filtering() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("different-masks.glb");
    write_fixture(&path, false, Some(0));
    let tiles = import_fixture(&path);
    let a = tiles[0].sample(4., 3., false);
    let b = tiles[1].sample(4., 3., false);
    eprintln!(
        "mismatched-mask base-level edge difference: {:.6}",
        color_difference(a, b)
    );
    assert!(color_difference(a, b) > 0.3, "{a:?} versus {b:?}");
}
