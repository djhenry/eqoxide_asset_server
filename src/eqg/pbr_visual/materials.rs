use super::*;
use crate::eqg::ZoneMesh;
use crate::static_scene::{StaticAlphaMode, StaticMaterial, StaticSurfaceModel};

// Coverage is an explicit exact-name policy. No shader prefix is interpreted.
pub(super) const ALPHA_MPL_BASIC_A: &str = "Alpha_MPLBasicA.fx";
pub(super) const ALPHA_MPL_BUMP_AT: &str = "Alpha_MPLBumpAT.fx";
pub(super) const ALPHA_MPL_BASIC_AT: &str = "Alpha_MPLBasicAT.fx";
pub(super) const OPAQUE_MPL_BASIC: &str = "Opaque_MPLBasic.fx";
const MPL_BUMP: &str = "Opaque_MPLBump.fx";
pub(super) const MPL_BUMP_2UV: &str = "Opaque_MPLBump2UV.fx";
const D: (&str, u32) = ("e_TextureDiffuse0", 2);
const N: (&str, u32) = ("e_TextureNormal0", 2);
const C: (&str, u32) = ("e_TextureCoverage0", 2);
const S: (&str, u32) = ("e_fShininess0", 0);
const F: (&str, u32) = ("e_TextureFallback0", 2);
const CS: (&str, u32) = ("e_fCoverageScale0", 0);
const SLIDE_1_X: (&str, u32) = ("e_fSlide1X", 0);
const SLIDE_1_Y: (&str, u32) = ("e_fSlide1Y", 0);
const SLIDE_2_X: (&str, u32) = ("e_fSlide2X", 0);
const SLIDE_2_Y: (&str, u32) = ("e_fSlide2Y", 0);
pub(super) const WATERFALL: &str = "Opaque_MaxWaterFall.fx";
pub(super) const MAX_LAVA: &str = "Opaque_MaxLava.fx";
pub(super) const DIFFUSE_1: &str = "e_TextureDiffuse1";
const GLOSS: &str = "e_fGloss0";
const ENVIRONMENT: &str = "e_TextureEnvironment";
const CE1_ALPHA_REFERENCE: u8 = 16;
pub(super) const CHROMA_MPL_BASIC_A: &str = "Chroma_MPLBasicA.fx";
pub(super) const CHROMA_MPL_BASIC_AT: &str = "Chroma_MPLBasicAT.fx";
pub(super) const CHROMA_MPL_BUMP_A: &str = "Chroma_MPLBumpA.fx";
pub(super) const CHROMA_MPL_BUMP_AT: &str = "Chroma_MPLBumpAT.fx";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::eqg) enum TiledRigidMaterialProfile {
    Q16Direct,
    Q16Groups,
    Q32,
}

// The nine-field form omits the slide suffix. The twelve-field form omits
// the environment property at the start of the complete thirteen-field set.
const WATER_PROPERTIES: [(&str, u32); 13] = [
    ("e_TextureEnvironment0", 2),
    D,
    N,
    ("e_fFresnelBias", 0),
    ("e_fFresnelPower", 0),
    ("e_fReflectionAmount", 0),
    ("e_fReflectionColor", 3),
    ("e_fWaterColor1", 3),
    ("e_fWaterColor2", 3),
    ("e_fSlide1X", 0),
    ("e_fSlide1Y", 0),
    ("e_fSlide2X", 0),
    ("e_fSlide2Y", 0),
];
pub(super) const OPAQUE_MAX_CG1: &str = "Opaque_MaxCG1.fx";
pub(super) const ADD_ALPHA_MAX_C1: &str = "AddAlpha_MaxC1.fx";
pub(super) const ALPHA_MAX_CE1: &str = "Alpha_MaxCE1.fx";
pub(super) const GLOW: &str = "e_TextureGlow0";

fn schema(shader: &str, property_count: usize) -> Result<&'static [(&'static str, u32)]> {
    Ok(match shader {
        "Opaque_MPLFull2UV.fx" => &[C, D, N, S],
        MPL_BUMP => &[C, D, N, CS],
        MPL_BUMP_2UV | "Opaque_MPLGB2UV.fx" => &[C, D, N],
        OPAQUE_MPL_BASIC if property_count == 0 => &[],
        OPAQUE_MPL_BASIC | "Opaque_MaxC1.fx" | "Chroma_MaxC1.fx" | ALPHA_MPL_BASIC_A => &[D],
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
        WATERFALL => &[D, SLIDE_1_X, SLIDE_1_Y, SLIDE_2_X, SLIDE_2_Y],
        CHROMA_MPL_BUMP_AT => &[C, D, F, N, CS],
        OPAQUE_MAX_CG1 => &[D, (GLOW, 2)],
        ADD_ALPHA_MAX_C1 => &[D],
        ALPHA_MAX_CE1 => &[
            D,
            (ENVIRONMENT, 2),
            (GLOSS, 0),
            S,
            ("e_fEnvMapStrength0", 0),
        ],
        "Opaque_MaxWater.fx" => match property_count {
            9 => &WATER_PROPERTIES[..9],
            13 => &WATER_PROPERTIES,
            _ => &WATER_PROPERTIES[1..],
        },
        _ => bail!("unsupported required shader {shader:?}"),
    })
}
pub(super) fn validate(
    shader: &str,
    props: &[report::PropertyReport],
    mesh: &ZoneMesh,
) -> Result<()> {
    validate_schema(shader, props)?;
    if shader == ALPHA_MAX_CE1 {
        ensure!(
            mesh.kind == MeshKind::Model && mesh.version == 2 && mesh.bone_count == Some(0),
            "{shader} requires an unskinned version 2 model"
        );
        for p in props.iter().filter(|p| p.kind == 0) {
            let value = f32::from_bits(p.value_word);
            ensure!(
                value.is_finite() && value >= 0. && (p.name != GLOSS || value <= 1.),
                "unsupported {shader} scalar {:?}: {value}",
                p.name
            );
        }
    }
    Ok(())
}

pub(super) fn validate_schema(shader: &str, props: &[report::PropertyReport]) -> Result<()> {
    validate_properties(shader, props, schema(shader, props.len())?)
}

pub(super) fn tiled_schema(
    shader: &str,
    property_count: usize,
    profile: TiledRigidMaterialProfile,
) -> Result<&'static [(&'static str, u32)]> {
    if profile == TiledRigidMaterialProfile::Q32 {
        // Exact property sets observed in q32 direct-placement models.
        match (shader, property_count) {
            (MAX_LAVA, _) => {
                return Ok(&[
                    D,
                    (DIFFUSE_1, 2),
                    N,
                    SLIDE_1_X,
                    SLIDE_1_Y,
                    SLIDE_2_X,
                    SLIDE_2_Y,
                ]);
            }
            (MPL_BUMP_2UV | "Opaque_MPLSB2UV.fx", 4) => return Ok(&[C, D, N, S]),
            (MPL_BUMP, 5) => return Ok(&[C, D, N, CS, S]),
            (ALPHA_MPL_BASIC_A, 2) => return Ok(&[D, S]),
            (ALPHA_MPL_BASIC_A | CHROMA_MPL_BASIC_A | CHROMA_MPL_BASIC_AT, 3) => {
                return Ok(&[D, F, S]);
            }
            (ALPHA_MPL_BUMP_AT, 3) => return Ok(&[D, N, CS]),
            (ALPHA_MPL_BUMP_AT, _) => return schema(CHROMA_MPL_BUMP_AT, property_count),
            (CHROMA_MPL_BUMP_AT, 4) => return Ok(&[C, D, N, CS]),
            (CHROMA_MPL_BUMP_AT, 5) => return Ok(&[C, D, N, CS, S]),
            (CHROMA_MPL_BUMP_A | CHROMA_MPL_BUMP_AT, 6) => return Ok(&[C, D, F, N, CS, S]),
            _ => {}
        }
    }
    // Accept the exact opaque property sets observed in packed q16 models.
    if profile != TiledRigidMaterialProfile::Q32 {
        match shader {
            "Opaque_MaxCB1.fx" | "Opaque_MaxCBS1.fx" | OPAQUE_MAX_CG1 => {
                return schema(shader, property_count);
            }
            _ => {}
        }
    }
    let extended_materials = profile != TiledRigidMaterialProfile::Q16Direct;
    Ok(match shader {
        CHROMA_MPL_BUMP_A if profile == TiledRigidMaterialProfile::Q16Groups => {
            schema(CHROMA_MPL_BUMP_AT, property_count)?
        }
        MPL_BUMP if property_count == 3 => &[C, D, CS],
        MPL_BUMP_2UV if extended_materials && property_count == 2 => &[D, N],
        MPL_BUMP | MPL_BUMP_2UV | CHROMA_MPL_BASIC_AT => schema(shader, property_count)?,
        OPAQUE_MPL_BASIC | "Opaque_MPLSB.fx" | WATERFALL | ALPHA_MPL_BASIC_A
        | CHROMA_MPL_BUMP_AT
            if extended_materials =>
        {
            schema(shader, property_count)?
        }
        "Opaque_MPLGB.fx" if extended_materials => &[C, D, N, CS],
        "Opaque_MPLRB.fx" if extended_materials => &[
            C,
            D,
            ("e_TextureEnvironment0", 2),
            N,
            CS,
            ("e_fEnvMapStrength0", 0),
            S,
        ],
        CHROMA_MPL_BASIC_A | ALPHA_MPL_BASIC_AT if extended_materials => &[D],
        _ => bail!("unsupported tiled rigid model shader {shader:?}"),
    })
}

pub(super) fn validate_tiled_properties(
    shader: &str,
    props: &[report::PropertyReport],
    schema: &[(&str, u32)],
    profile: TiledRigidMaterialProfile,
) -> Result<()> {
    let has = |name| props.iter().any(|property| property.name == name);
    let schema: &[(&str, u32)] = match (profile, shader, props.len()) {
        // These authored sets have the same length as their original forms.
        (TiledRigidMaterialProfile::Q32, MPL_BUMP, 4) if has(N.0) && has(S.0) => &[D, N, CS, S],
        (TiledRigidMaterialProfile::Q32, MPL_BUMP, 4) if has(S.0) => &[C, D, CS, S],
        (TiledRigidMaterialProfile::Q32, CHROMA_MPL_BUMP_AT, 5) if has(F.0) => &[C, D, F, N, CS],
        _ => schema,
    };
    validate_properties(shader, props, schema)
}

pub(super) fn validate_properties(
    shader: &str,
    props: &[report::PropertyReport],
    schema: &[(&str, u32)],
) -> Result<()> {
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
        "e_TextureEnvironment0" | ENVIRONMENT => TextureRole::Environment,
        "e_TextureFallback0" => TextureRole::Fallback,
        GLOW => TextureRole::Glow,
        _ => bail!("unsupported texture property"),
    })
}
pub(super) fn material(name: String, shader: &str, texture_index: Option<usize>) -> StaticMaterial {
    let water = shader == "Opaque_MaxWater.fx";
    let alpha_mode = match shader {
        "Opaque_MaxWater.fx" | WATERFALL | ALPHA_MPL_BASIC_A | ALPHA_MPL_BASIC_AT
        | ALPHA_MPL_BUMP_AT | ADD_ALPHA_MAX_C1 | ALPHA_MAX_CE1 => StaticAlphaMode::Blend,
        "Chroma_MaxC1.fx" | "Chroma_MaxCB1.fx" => StaticAlphaMode::Mask {
            cutoff: 192.0 / 255.0,
        },
        // With unity tint, the source doubled-alpha test reduces to this cutoff.
        CHROMA_MPL_BASIC_A | CHROMA_MPL_BASIC_AT => StaticAlphaMode::Mask {
            cutoff: 96.0 / 255.0,
        },
        CHROMA_MPL_BUMP_A | CHROMA_MPL_BUMP_AT => StaticAlphaMode::Mask {
            cutoff: 48.0 / 255.0,
        },
        _ => StaticAlphaMode::Opaque,
    };
    StaticMaterial {
        name,
        base_color: [1., 1., 1., if water { 0.55 } else { 1. }],
        texture_index,
        alpha_mode,
        double_sided: water,
    }
}
pub(super) fn surface(
    shader: &str,
    properties: &[report::PropertyReport],
) -> Result<StaticSurfaceModel> {
    let roughness = match shader {
        ADD_ALPHA_MAX_C1 => return Ok(StaticSurfaceModel::Unlit),
        "Opaque_MaxWater.fx" | WATERFALL => 0.2,
        ALPHA_MAX_CE1 => {
            let gloss = properties
                .iter()
                .find(|p| p.name == GLOSS)
                .context("missing CE1 gloss")?;
            1. - f32::from_bits(gloss.value_word)
        }
        _ => 1.,
    };
    Ok(StaticSurfaceModel::Pbr {
        metallic: 0.,
        roughness,
    })
}

pub(super) fn validate_ce1_diffuse_alpha(image: &image::DynamicImage) -> Result<()> {
    // The static unity-tint path can use ordinary glTF BLEND wherever the
    // source alpha test would pass across the whole base image.
    let passes = match image {
        image::DynamicImage::ImageRgba8(image) => {
            image.pixels().all(|p| p.0[3] >= CE1_ALPHA_REFERENCE)
        }
        image::DynamicImage::ImageRgba16(image) => image
            .pixels()
            .all(|p| p.0[3] >= u16::from(CE1_ALPHA_REFERENCE) * 257),
        _ => bail!("unsupported decoded CE1 diffuse samples"),
    };
    ensure!(
        passes,
        "{ALPHA_MAX_CE1} diffuse has alpha below {CE1_ALPHA_REFERENCE}/255 at the base level"
    );
    Ok(())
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
