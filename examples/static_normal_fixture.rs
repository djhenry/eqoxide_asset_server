//! Authored normal-map swatches for checking tangent orientation in glTF readers.
use anyhow::{ensure, Context, Result};
use eqoxide_asset_server::static_scene::{
    write_static_visual_with_pbr_bindings, StaticAlphaMode, StaticInstance, StaticMaterial,
    StaticMaterialProfile, StaticMesh, StaticNormalTexture, StaticPbrBindings, StaticPrimitive,
    StaticScene, StaticTexture,
};
use glam::{Mat4, Vec3};
use std::{collections::BTreeMap, io::Cursor, path::Path};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let output = args
        .next()
        .context("usage: static_normal_fixture OUTPUT.glb")?;
    ensure!(
        args.next().is_none(),
        "usage: static_normal_fixture OUTPUT.glb"
    );

    let mut png = Cursor::new(Vec::new());
    image::RgbImage::from_raw(
        2,
        2,
        vec![204, 128, 230, 128, 204, 230, 51, 128, 230, 128, 51, 230],
    )
    .context("invalid normal fixture pixel count")?
    .write_to(&mut png, image::ImageFormat::Png)?;
    let mut scene = StaticScene {
        textures: vec![StaticTexture {
            name: "Signed tangent directions".into(),
            png_bytes: png.into_inner(),
        }],
        ..Default::default()
    };
    let mut normal_textures = BTreeMap::new();
    for (index, name) in ["Control", "Normal map", "Mirrored U", "Tilted"]
        .into_iter()
        .enumerate()
    {
        let mut uvs = vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        if name == "Mirrored U" {
            for uv in &mut uvs {
                uv[0] = 1. - uv[0];
            }
        }
        scene.meshes.push(StaticMesh {
            name: name.into(),
            positions: vec![[-1., -1., 0.], [1., -1., 0.], [1., 1., 0.], [-1., 1., 0.]],
            normals: vec![[0., 0., 1.]; 4],
            uvs,
            primitives: vec![StaticPrimitive {
                indices: vec![0, 1, 2, 0, 2, 3],
                material_index: index,
                colors: None,
            }],
        });
        scene.materials.push(StaticMaterial {
            name: name.into(),
            base_color: [0.65, 0.65, 0.65, 1.],
            texture_index: None,
            alpha_mode: StaticAlphaMode::Opaque,
            double_sided: false,
        });
        let tilt = if name == "Tilted" { 0.4 } else { 0. };
        scene.instances.push(StaticInstance {
            mesh_index: index,
            matrix: (Mat4::from_translation(Vec3::new((index as f32 - 1.5) * 2.5, 0., 0.))
                * Mat4::from_rotation_y(tilt))
            .to_cols_array_2d(),
        });
        if index != 0 {
            normal_textures.insert(
                index,
                StaticNormalTexture {
                    texture_index: 0,
                    scale: 0.65,
                },
            );
        }
    }
    let revision = blake3::hash(include_bytes!("static_normal_fixture.rs")).to_hex();
    let report = write_static_visual_with_pbr_bindings(
        &scene,
        &Default::default(),
        StaticMaterialProfile::ScalarPbrV1,
        StaticPbrBindings {
            emission: &BTreeMap::new(),
            normal_textures: &normal_textures,
        },
        revision.as_str(),
        Path::new(&output),
    )?;
    println!("{}", serde_json::to_string_pretty(&report.requirements)?);
    Ok(())
}
