use super::*;
use crate::static_scene::{StaticAlphaMode, StaticMaterial, StaticSurfaceModel};

// Coverage is an explicit exact-name policy. No shader prefix is interpreted.
const D: (&str, u32) = ("e_TextureDiffuse0", 2);
const N: (&str, u32) = ("e_TextureNormal0", 2);
const C: (&str, u32) = ("e_TextureCoverage0", 2);
const S: (&str, u32) = ("e_fShininess0", 0);
const CS: (&str, u32) = ("e_fCoverageScale0", 0);
pub(super) const CHROMA_MPL_BASIC_AT: &str = "Chroma_MPLBasicAT.fx";
pub(super) const OPAQUE_MAX_CG1: &str = "Opaque_MaxCG1.fx";
pub(super) const ADD_ALPHA_MAX_C1: &str = "AddAlpha_MaxC1.fx";
pub(super) const GLOW: &str = "e_TextureGlow0";
fn schema(shader: &str, property_count: usize) -> Result<&'static [(&'static str, u32)]> {
    Ok(match shader {
        "Opaque_MPLFull2UV.fx" => &[C, D, N, S],
        "Opaque_MPLBump.fx" => &[C, D, N, CS],
        "Opaque_MPLBump2UV.fx" => &[C, D, N],
        "Opaque_MPLBasic.fx" | "Opaque_MaxC1.fx" | "Chroma_MaxC1.fx" => &[D],
        "Opaque_MPLSB.fx" => &[C, D, N, CS, S],
        "Opaque_MaxCB1.fx" | "Chroma_MaxCB1.fx" | "Opaque_OpaqueSModelCB1Max.fx" => &[D, N],
        "Opaque_OpaqueSModelCBGG1Max.fx" => &[D, N, ("e_fBumpiness0", 0), S],
        "Opaque_MaxCBSGE1.fx" | "Opaque_MaxCBSE1.fx" => &[
            D,
            ("e_TextureEnvironment0", 2),
            N,
            ("e_fEnvMapStrength0", 0),
            S,
        ],
        "Opaque_MaxCBSG1.fx" | "Opaque_MaxCBS1.fx" => &[D, N, S],
        CHROMA_MPL_BASIC_AT => &[D],
        OPAQUE_MAX_CG1 => &[D, (GLOW, 2)],
        ADD_ALPHA_MAX_C1 => &[D],
        "Opaque_MaxWater.fx" if property_count == 9 => &[
            D,
            N,
            ("e_TextureEnvironment0", 2),
            ("e_fFresnelBias", 0),
            ("e_fFresnelPower", 0),
            ("e_fReflectionAmount", 0),
            ("e_fReflectionColor", 3),
            ("e_fWaterColor1", 3),
            ("e_fWaterColor2", 3),
        ],
        "Opaque_MaxWater.fx" => &[
            D,
            N,
            ("e_fFresnelBias", 0),
            ("e_fFresnelPower", 0),
            ("e_fReflectionAmount", 0),
            ("e_fReflectionColor", 3),
            ("e_fSlide1X", 0),
            ("e_fSlide1Y", 0),
            ("e_fSlide2X", 0),
            ("e_fSlide2Y", 0),
            ("e_fWaterColor1", 3),
            ("e_fWaterColor2", 3),
        ],
        _ => bail!("unsupported required shader {shader:?}"),
    })
}
pub(super) fn validate(shader: &str, props: &[report::PropertyReport]) -> Result<()> {
    let schema = schema(shader, props.len())?;
    ensure!(
        props.len() == schema.len(),
        "mandatory property set cardinality mismatch for {shader}"
    );
    let mut seen = BTreeSet::new();
    for p in props {
        ensure!(seen.insert(p.name.as_str()), "duplicate material property");
        ensure!(
            schema.contains(&(p.name.as_str(), p.kind)),
            "unknown or wrong-kind material property {:?} for {shader}",
            p.name
        );
    }
    Ok(())
}
pub(super) fn role(shader: &str, name: &str) -> Result<TextureRole> {
    Ok(match name {
        "e_TextureDiffuse0" if shader == ADD_ALPHA_MAX_C1 => TextureRole::AdditiveDiffuse,
        "e_TextureDiffuse0" => TextureRole::Diffuse,
        "e_TextureNormal0" => TextureRole::Normal,
        "e_TextureCoverage0" => TextureRole::Coverage,
        "e_TextureEnvironment0" => TextureRole::Environment,
        GLOW => TextureRole::Glow,
        _ => bail!("unsupported texture property"),
    })
}
pub(super) fn material(name: String, shader: &str, texture_index: usize) -> StaticMaterial {
    let water = shader == "Opaque_MaxWater.fx";
    let alpha_mode = match shader {
        "Opaque_MaxWater.fx" | ADD_ALPHA_MAX_C1 => StaticAlphaMode::Blend,
        "Chroma_MaxC1.fx" | "Chroma_MaxCB1.fx" => StaticAlphaMode::Mask {
            cutoff: 192.0 / 255.0,
        },
        // With unity tint, the source doubled-alpha test reduces to this cutoff.
        CHROMA_MPL_BASIC_AT => StaticAlphaMode::Mask {
            cutoff: 96.0 / 255.0,
        },
        _ => StaticAlphaMode::Opaque,
    };
    StaticMaterial {
        name,
        base_color: [1., 1., 1., if water { 0.55 } else { 1. }],
        texture_index: Some(texture_index),
        alpha_mode,
        double_sided: water,
    }
}
pub(super) fn surface(shader: &str) -> StaticSurfaceModel {
    if shader == ADD_ALPHA_MAX_C1 {
        return StaticSurfaceModel::Unlit;
    }
    StaticSurfaceModel::Pbr {
        metallic: 0.,
        roughness: if shader == "Opaque_MaxWater.fx" {
            0.2
        } else {
            1.
        },
    }
}

pub(super) fn glow_factor(image: &image::DynamicImage) -> Result<[f32; 3]> {
    fn constant_rgb<T: Copy + PartialEq + Into<f64>>(samples: &[T], max: f64) -> Result<[f32; 3]> {
        let mut pixels = samples.chunks_exact(4);
        let first = pixels.next().context("empty glow image")?;
        ensure!(
            pixels.all(|pixel| pixel[..3] == first[..3]),
            "constant decoded glow RGB required"
        );
        Ok([first[0], first[1], first[2]].map(|sample| {
            let srgb = sample.into() / max;
            (if srgb <= 0.04045 {
                srgb / 12.92
            } else {
                ((srgb + 0.055) / 1.055).powf(2.4)
            }) as f32
        }))
    }
    match image {
        image::DynamicImage::ImageRgba8(image) => constant_rgb(image.as_raw(), f64::from(u8::MAX)),
        image::DynamicImage::ImageRgba16(image) => {
            constant_rgb(image.as_raw(), f64::from(u16::MAX))
        }
        _ => bail!("unsupported decoded glow samples"),
    }
}
