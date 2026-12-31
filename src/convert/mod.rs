#![allow(dead_code, unused_imports)]
mod appearance;
mod dds;
mod texture;
pub use texture::TextureDecodePolicy;
pub(crate) use texture::{
    decode_rgba as decode_texture_rgba, encode_png as encode_texture_rgba_png,
    DecodeProfile as TextureDecodeProfile,
};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use glam::{Mat4, Quat, Vec3};
use libeq_wld::parser::{
    Dag, DmSpriteDef2, DrawStyle, HierarchicalSpriteDef, MaterialType, RenderMethod, Track,
    TrackDef, WldDoc,
};

pub(crate) struct PrimitiveData {
    pub(crate) indices: Vec<u32>,
    pub(crate) material_idx: usize,
    /// Optional per-primitive glTF `extras` object. Used to tag face and hair
    /// variant primitives on Luclin humanoid character models so the client can
    /// select the correct variant from Spawn_Struct face/hairstyle fields.
    pub(crate) extras: Option<serde_json::Value>,
}

pub(crate) struct MeshData {
    pub(crate) name: String,
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) uvs: Vec<[f32; 2]>,
    pub(crate) primitives: Vec<PrimitiveData>,
}

pub(crate) struct TextureData {
    pub(crate) name: String,
    pub(crate) png_bytes: Vec<u8>,
}

/// Transparency mode for WLD render methods and verified EQG material adapters.
/// Legacy conversion uses this for both texture alpha and glTF material output.
/// Common source material normalization keeps texture decoding policy separate.
///
/// `Ord` is derived (variant order, then `Blend`'s permille) purely so callers can
/// key a `BTreeMap` or sort by it for a deterministic bake — it carries no visual
/// meaning.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub enum AlphaMode {
    #[default]
    Opaque,
    /// Cutout: palette index 0 becomes transparent; glTF `alphaMode: MASK`.
    Masked,
    /// Texture-alpha cutout with an explicit normalized byte threshold.
    Cutout(u8),
    /// Semi-transparent blend; opacity in permille (1000 = opaque). glTF `alphaMode: BLEND`.
    Blend(u16),
    /// Additive blend (EQ glow/fire). glTF `alphaMode: BLEND` + `extras.eqAdditive`.
    Additive,
}

pub(crate) struct MaterialData {
    pub(crate) name: String,
    pub(crate) texture_idx: Option<usize>,
    pub(crate) base_color: [f32; 4],
    pub(crate) alpha_mode: AlphaMode,
    /// For EQ animated textures (fire/water/lava): `(frame_interval_ms, frame image
    /// names incl. frame 0)`. The client cycles these frames at the interval. `None`
    /// for static textures.
    pub(crate) anim: Option<(u32, Vec<String>)>,
}

/// Build the glTF material JSON object for a [`MaterialData`], including the
/// `alphaMode`/`alphaCutoff` (and additive `extras`) derived from its EQ render
/// method. Shared by all three GLB writers so transparency is emitted uniformly.
fn material_to_gltf(mat: &MaterialData) -> serde_json::Value {
    // Blended materials carry opacity in the baseColorFactor alpha (which glTF
    // multiplies into the texture); masked/opaque keep full alpha.
    let base_alpha = match mat.alpha_mode {
        AlphaMode::Blend(permille) => permille as f32 / 1000.0,
        _ => mat.base_color[3],
    };
    let pbr = if let Some(ti) = mat.texture_idx {
        serde_json::json!({
            "baseColorTexture": { "index": ti },
            "baseColorFactor": [1.0, 1.0, 1.0, base_alpha],
            "metallicFactor": 0.0,
            "roughnessFactor": 1.0,
        })
    } else {
        let mut bc = mat.base_color;
        bc[3] = base_alpha;
        serde_json::json!({ "baseColorFactor": bc, "metallicFactor": 0.0, "roughnessFactor": 1.0 })
    };
    let mut m = serde_json::json!({
        "name": mat.name,
        "pbrMetallicRoughness": pbr,
        "doubleSided": true,
    });
    let mut extras = serde_json::Map::new();
    match mat.alpha_mode {
        AlphaMode::Opaque => {}
        AlphaMode::Cutout(threshold) => {
            m["alphaMode"] = serde_json::json!("MASK");
            m["alphaCutoff"] = serde_json::json!(f32::from(threshold) / 255.0);
        }
        AlphaMode::Masked => {
            m["alphaMode"] = serde_json::json!("MASK");
            m["alphaCutoff"] = serde_json::json!(0.5);
        }
        AlphaMode::Blend(_) => {
            m["alphaMode"] = serde_json::json!("BLEND");
        }
        AlphaMode::Additive => {
            // glTF has no additive mode; flag it for the client via extras.
            m["alphaMode"] = serde_json::json!("BLEND");
            extras.insert("eqAdditive".into(), serde_json::json!(true));
        }
    }
    // Animated texture (fire/water/lava): emit frame interval + frame image names so
    // the client can cycle them. glTF has no native texture-frame animation.
    if let Some((ms, frames)) = &mat.anim {
        extras.insert(
            "eqAnim".into(),
            serde_json::json!({ "ms": ms, "frames": frames }),
        );
    }
    if !extras.is_empty() {
        m["extras"] = serde_json::Value::Object(extras);
    }
    m
}

/// A glTF node for the instanced writer: references a mesh by index, with an
/// optional column-major 4x4 transform `matrix` (identity when `None`).
pub(crate) struct NodeDef {
    pub(crate) mesh_idx: usize,
    /// Column-major 4x4 (glTF convention). `None` => identity (no `matrix` emitted).
    pub(crate) matrix: Option<[[f32; 4]; 4]>,
}

pub fn s3d_to_glb(input_s3d: &Path, output_glb: &Path, skinned: bool) -> Result<()> {
    s3d_to_glb_model(input_s3d, output_glb, skinned, None)
}

/// Like `s3d_to_glb`, but `model_code` selects a single model (its 3-char EQ code,
/// e.g. "SKE", "BEA") out of a multi-model character archive. `None` converts the
/// whole archive (one model per archive, e.g. the per-race `global*_chr.s3d`).
pub fn s3d_to_glb_model(input_s3d: &Path, output_glb: &Path, skinned: bool, model_code: Option<&str>) -> Result<()> {
    if skinned {
        convert_s3d_to_glb_skinned(input_s3d, output_glb, model_code)?;
    } else {
        convert_s3d_to_glb(input_s3d, output_glb)?;
    }
    Ok(())
}

fn convert_s3d_to_glb(input: &Path, output: &Path) -> Result<()> {
    let file = fs::File::open(input)
        .with_context(|| format!("failed to open {}", input.display()))?;
    let mut pfs = libeq_pfs::PfsReader::open(file)
        .with_context(|| format!("failed to parse PFS: {}", input.display()))?;

    let filenames: Vec<String> = pfs
        .filenames()
        .with_context(|| "failed to list filenames")?;

    let wld_files: Vec<&str> = filenames
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".wld"))
        .map(|f| f.as_str())
        .collect();

    // Merge ALL WLD meshes into a SINGLE glTF mesh.
    // This is critical because the renderer applies one x_center/z_center offset
    // to all primitives — if meshes are separate, the centering shifts smaller
    // meshes (like eyes) away from the body.
    let mut merged_positions: Vec<[f32; 3]> = Vec::new();
    let mut merged_normals: Vec<[f32; 3]> = Vec::new();
    let mut merged_uvs: Vec<[f32; 2]> = Vec::new();
    let mut merged_primitives: Vec<PrimitiveData> = Vec::new();
    let mut texture_map: HashMap<String, usize> = HashMap::new();
    let mut materials: Vec<MaterialData> = Vec::new();
    let mut textures: Vec<TextureData> = Vec::new();
    let mut total_wld_meshes: usize = 0;

    for wld_name in &wld_files {
        let wld_bytes = match pfs.get(wld_name) {
            Ok(Some(b)) => b,
            Ok(None) => continue,
            Err(e) => {
                eprintln!("  warning: failed to read {}: {}", wld_name, e);
                continue;
            }
        };

        let wld = match libeq_wld::load(&wld_bytes) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("  warning: failed to parse {}: {}", wld_name, e);
                continue;
            }
        };

        // Low-level pass: build the skeletal bind pose and pose every skinned
        // mesh into model space. Character meshes (DmSpriteDef2 with skin
        // assignment groups) store vertices in bone-local space; without the
        // bind-pose bone transforms applied they collapse into an overlapping
        // blob. Keyed by mesh name so the high-level loop below can pick up the
        // posed geometry. Zone/object meshes have no skin groups and fall back
        // to raw positions.
        let posed: HashMap<String, (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<bool>)> =
            match WldDoc::parse(&wld_bytes) {
                Ok(doc) => match build_bind_pose(&doc) {
                    Some(bind) => {
                        let mut map = HashMap::new();
                        for frag in doc.fragment_iter::<DmSpriteDef2>() {
                            let name = doc
                                .get_string(frag.name_reference)
                                .unwrap_or("")
                                .to_string();
                            if let Some(geo) = pose_skinned_mesh(frag, &bind) {
                                map.insert(name, geo);
                            }
                        }
                        eprintln!(
                            "  built bind pose ({} bones), posed {} skinned mesh(es)",
                            bind.world.len(),
                            map.len()
                        );
                        map
                    }
                    None => HashMap::new(),
                },
                // `libeq_wld::load` already parsed this WLD above; a second parse
                // failing here means something is genuinely inconsistent — don't
                // paper over it with an empty (unposed) map.
                Err(errs) => {
                    anyhow::bail!("re-parse {wld_name} for bind pose: {errs:?}");
                }
            };

        for mesh in wld.meshes() {
            let mesh_name = mesh.name().unwrap_or("unnamed").to_string();

            // Use skeletally-posed geometry if available; otherwise fall back to
            // the raw (already Y-up) positions for non-skinned meshes.
            let posed_geo = posed.get(&mesh_name);
            let (all_positions, all_normals, outliers) = match posed_geo {
                Some((p, n, o)) => (p.clone(), n.clone(), o.clone()),
                None => {
                    let p = mesh.positions();
                    let len = p.len();
                    (p, mesh.normals(), vec![false; len])
                }
            };
            if all_positions.is_empty() {
                continue;
            }

            let all_uvs = mesh.texture_coordinates();

            // Skip eye meshes only when they could NOT be posed. A posed eye mesh
            // is correctly placed at its head bone; an unposed one sits at the
            // origin and gets misaligned by the renderer's centering.
            if posed_geo.is_none() && mesh_name.to_uppercase().contains("EYE") {
                eprintln!("  skipping unposed eye mesh '{}'", mesh_name);
                continue;
            }

            // Index offset: new primitives reference vertices starting from
            // the current end of the merged buffer.
            let index_offset = merged_positions.len() as u32;

            // Append vertices to merged buffer.
            merged_positions.extend_from_slice(&all_positions);
            merged_normals.extend_from_slice(&all_normals);
            merged_uvs.extend_from_slice(&all_uvs);

            // Build per-primitive index lists with offset.
            let mut prim_count = 0;
            for primitive in mesh.primitives() {
                let raw_indices: Vec<u32> = primitive.indices();
                if raw_indices.is_empty() {
                    continue;
                }

                // Drop triangles that reference flagged placeholder vertices
                // (stray attachment-point geometry), then offset the surviving
                // indices into the merged vertex buffer.
                let mut prim_indices: Vec<u32> = Vec::with_capacity(raw_indices.len());
                for tri in raw_indices.chunks_exact(3) {
                    let drop = tri
                        .iter()
                        .any(|&i| outliers.get(i as usize).copied().unwrap_or(false));
                    if drop {
                        continue;
                    }
                    for &i in tri {
                        prim_indices.push(i + index_offset);
                    }
                }
                if prim_indices.is_empty() {
                    continue;
                }

                let material = primitive.material();
                let texture_source = material.base_color_texture().and_then(|t| t.source());

                let material_idx = get_or_create_material(
                    &mut materials,
                    &mut texture_map,
                    &mut textures,
                    &material,
                    texture_source.as_deref(),
                    &mut pfs,
                )?;

                merged_primitives.push(PrimitiveData {
                    indices: prim_indices,
                    material_idx,
                    extras: None,
                });
                prim_count += 1;
            }

            if prim_count > 0 {
                eprintln!("  mesh '{}': {} verts, {} primitives (offset={})",
                    mesh_name, all_positions.len(), prim_count, index_offset);
                total_wld_meshes += 1;
            }
        }
    }

    if merged_primitives.is_empty() {
        anyhow::bail!("no meshes found in {}", input.display());
    }

    // Create a single merged mesh.
    let all_meshes = vec![MeshData {
        name: "combined".to_string(),
        positions: merged_positions,
        normals: merged_normals,
        uvs: merged_uvs,
        primitives: merged_primitives,
    }];

    eprintln!(
        "  merged {} WLD meshes into 1 glTF mesh ({} verts, {} prims), {} materials, {} textures",
        total_wld_meshes,
        all_meshes[0].positions.len(),
        all_meshes[0].primitives.len(),
        materials.len(),
        textures.len()
    );

    write_glb(output, &all_meshes, &materials, &textures)
}

/// Append a material for `material`, resolving its texture through `texture_map`
/// (keyed by source + alpha mode) so identical textures share one buffer entry.
///
/// A material with no texture source stays untextured. A material that *names* a
/// texture which cannot be read, decoded, or found in the archive is a hard
/// error — never a silently untextured primitive (issue #50).
fn get_or_create_material(
    materials: &mut Vec<MaterialData>,
    texture_map: &mut HashMap<String, usize>,
    textures: &mut Vec<TextureData>,
    material: &libeq_wld::Material<'_>,
    texture_source: Option<&str>,
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
) -> Result<usize> {
    let mat_name = material.name().unwrap_or("unnamed").to_string();
    let alpha_mode = alpha_mode_from_render(material.render_method());

    let texture_idx = if let Some(src) = texture_source {
        // Key by (source, alpha_mode): masked keys out index 0 and blend bakes
        // opacity into alpha, so the decoded bytes differ per mode — never dedup
        // the same texture across modes.
        let cache_key = format!("{}\0{:?}", src, alpha_mode);
        if let Some(&idx) = texture_map.get(&cache_key) {
            Some(idx)
        } else {
            let tex_name = src.to_lowercase();
            let png_bytes = load_texture_from_archive(pfs, &tex_name, alpha_mode)
                .with_context(|| format!("material '{mat_name}' texture '{tex_name}'"))?
                .with_context(|| {
                    format!("material '{mat_name}' references texture '{tex_name}', which is in no archive")
                })?;
            let idx = textures.len();
            textures.push(TextureData {
                name: tex_name,
                png_bytes,
            });
            texture_map.insert(cache_key, idx);
            Some(idx)
        }
    } else {
        None
    };

    let idx = materials.len();
    materials.push(MaterialData {
        name: mat_name,
        texture_idx,
        base_color: [1.0, 1.0, 1.0, 1.0],
        alpha_mode,
        anim: None, // character/weapon model textures: keep first frame only
    });
    Ok(idx)
}

/// Map an EQ material's `RenderMethod` to our [`AlphaMode`]. Foliage and other
/// cutout surfaces are `TransparentMasked`/`TransparentMaskedPassable`; the
/// `Transparent25/50/75` types are semi-transparent blends; the additive types
/// are EQ glow/fire surfaces. Everything else renders opaque.
pub(crate) fn alpha_mode_from_render(rm: &RenderMethod) -> AlphaMode {
    match rm {
        RenderMethod::UserDefined { material_type } => match material_type {
            MaterialType::TransparentMasked | MaterialType::TransparentMaskedPassable => {
                AlphaMode::Masked
            }
            MaterialType::Transparent25 => AlphaMode::Blend(250),
            MaterialType::Transparent50 => AlphaMode::Blend(500),
            MaterialType::Transparent75 => AlphaMode::Blend(750),
            MaterialType::TransparentAdditive | MaterialType::TransparentAdditiveUnlit => {
                AlphaMode::Additive
            }
            _ => AlphaMode::Opaque,
        },
        RenderMethod::Standard { .. } => AlphaMode::Opaque,
    }
}

/// True for WLD render methods the native client does NOT draw — invisible boundary
/// geometry: zone sky-lids, underworld planes, and invisible walls. Two encodings exist:
/// `RenderMethod::Standard` with `DrawStyle::Transparent` (raw render method 0 — e.g. the
/// qeynos boundary shell: 809 prims spanning height −100..+100, "textured" w1.bmp, which
/// rendered as an opaque black box enclosing the whole city, eqoxide#213), and
/// `MaterialType::Boundary` / `InvisibleUnknown*` under `UserDefined`. These faces are
/// usually SOLID — collision keeps them via `Mesh::collision_indices()` (a separate,
/// flag-based path), so skipping them here removes them from RENDER geometry only,
/// matching native-client behavior (you collide with the sky barrier but never see it).
pub(crate) fn is_invisible_render_method(rm: &RenderMethod) -> bool {
    match rm {
        RenderMethod::Standard { draw_style, .. } => *draw_style == DrawStyle::Transparent,
        RenderMethod::UserDefined { material_type } => matches!(
            material_type,
            MaterialType::Boundary
                | MaterialType::InvisibleUnknown
                | MaterialType::InvisibleUnknown2
                | MaterialType::InvisibleUnknown3
        ),
    }
}

/// Detect if a WLD material name refers to a Luclin head-region material.
/// Material names follow the pattern `{RACE}HE000{N}_MDF` (e.g. `ELFHE0001_MDF`,
/// `ELFHE0008_MDF`) where N ∈ 1..=8 corresponds to one of the 8 head polygon
/// groups that together form the full Luclin character head.
///
/// N ∈ {1, 4, 5}: hairstyle-swappable regions.
/// N ∈ {2, 3, 6, 7, 8}: fixed regions (ears, neck, features, forehead).
/// Returns N when matched, None otherwise.
fn head_region_from_material_name(name: &str) -> Option<u8> {
    let u = name.to_uppercase();
    let stem = u.trim_end_matches("_MDF");
    // The suffix "HE000{N}" is 6 characters; the 3-char race prefix precedes it.
    if stem.len() >= 6 {
        let tail = &stem[stem.len() - 6..];
        if tail.starts_with("HE000") {
            let n = tail.as_bytes()[5];
            if n >= b'1' && n <= b'8' {
                return Some(n - b'0');
            }
        }
    }
    None
}

/// The race/sex code that prefixes a head-region material name — everything
/// before the trailing `HE000{N}` group. `ELFHE0002_MDF` → `"elf"`,
/// `FROHE0002_MDF` → `"fro"`. `None` when `name` is not a head-region material.
///
/// This is the code the head-skin *texture* files actually carry, which is not
/// always the archive stem: `globalfroglok_chr.s3d` ships `fro*` / `frg*`
/// textures whose material is `FROHE000N_MDF`, so [`race_code_from_archive`]
/// ("froglok") builds names that never resolve.
fn head_material_prefix(name: &str) -> Option<String> {
    head_region_from_material_name(name)?;
    let u = name.to_uppercase();
    let stem = u.trim_end_matches("_MDF");
    Some(stem[..stem.len() - 6].to_lowercase())
}

/// Load a texture by filename from the PFS archive, caching in `texture_map` to
/// avoid duplicate buffer entries. `Ok(Some(idx))` is the index in `textures`;
/// `Ok(None)` means the file is genuinely absent from this archive (the caller
/// decides whether that is fatal — a speculative face-variant probe skips it, a
/// named region requires it); `Err` means it was present but unreadable.
fn load_or_cache_texture(
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
    name: &str,
    alpha_mode: AlphaMode,
    textures: &mut Vec<TextureData>,
    texture_map: &mut HashMap<String, usize>,
) -> Result<Option<usize>> {
    let cache_key = format!("{}\0{:?}", name, alpha_mode);
    if let Some(&idx) = texture_map.get(&cache_key) {
        return Ok(Some(idx));
    }
    match load_texture_from_archive(pfs, name, alpha_mode)? {
        Some(png_bytes) => {
            let idx = textures.len();
            textures.push(TextureData { name: name.to_string(), png_bytes });
            texture_map.insert(cache_key, idx);
            Ok(Some(idx))
        }
        None => Ok(None),
    }
}

/// Resolve a Luclin head-region skin texture for region `n`, face `face` (0 for
/// the fixed regions). Widens past the reconstructed `{race_code}hesk{face}{n}`
/// name — which only the 25 base `global{code}_chr.s3d` race/sex archives ship —
/// by also trying, in order:
///   1. `{race_code}hesk{face}{n}` — the archive-stem name; unchanged for every
///      race whose archive stem *is* its texture prefix.
///   2. `{mat_prefix}hesk{face}{n}` — the material's own race/sex code, for an
///      archive whose stem differs from its texture prefix (`globalpcfroglok_chr`
///      → `frm` / `frf`).
///   3. `{mat_prefix}he000{n}` and the material's declared base-colour texture —
///      face `0` only — for an archive that ships no `hesk` head-skin family at
///      all (`globalfroglok_chr` → `frohe0002`). Such a race has no runtime
///      face-swap, so only the base face is emitted.
///
/// `Ok(Some((name, idx)))` is the resolved texture; `Ok(None)` means no candidate
/// exists in the archive (the caller decides whether that is fatal); `Err` means
/// a candidate was present but unreadable.
#[allow(clippy::too_many_arguments)]
fn resolve_head_skin_texture(
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
    race_code: &str,
    mat_name: &str,
    mat_texture: Option<&str>,
    n: u8,
    face: u8,
    textures: &mut Vec<TextureData>,
    texture_map: &mut HashMap<String, usize>,
) -> Result<Option<(String, usize)>> {
    let mat_prefix = head_material_prefix(mat_name);
    let mut candidates: Vec<String> = Vec::new();
    let mut push = |c: String| {
        if !c.is_empty() && !candidates.contains(&c) {
            candidates.push(c);
        }
    };
    if !race_code.is_empty() {
        push(format!("{race_code}hesk{face}{n}"));
    }
    if let Some(p) = &mat_prefix {
        push(format!("{p}hesk{face}{n}"));
    }
    if face == 0 {
        if let Some(p) = &mat_prefix {
            push(format!("{p}he000{n}"));
        }
        if let Some(t) = mat_texture {
            // WLD texture refs are frequently upper-case; the archive file
            // table is not. `get_or_create_material` lower-cases the same way.
            push(t.to_lowercase());
        }
    }
    for cand in candidates {
        if let Some(idx) =
            load_or_cache_texture(pfs, &cand, AlphaMode::Opaque, textures, texture_map)?
        {
            return Ok(Some((cand, idx)));
        }
    }
    Ok(None)
}

/// Extract the 3-char EQ race/sex code from a Luclin character archive path.
/// `globalelf_chr.s3d` → `"elf"`, `globalhum_chr.s3d` → `"hum"`, etc.
fn race_code_from_archive(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?.to_lowercase();
    let tail = stem.strip_prefix("global")?;
    let code = tail.split('_').next()?;
    // Only Luclin PLAYER-race archives (globalelf_chr, globalhum_chr, …) drive the
    // head-skin face-variant path. The NUMBERED globals (global2_chr, global3_chr, …)
    // hold old-world CREATURE models (bears, wolves, …). A numeric "race code" like
    // "2" would (a) be wrong and (b) make any creature material whose name happens to
    // end in "HE000{N}" — e.g. the bear's BEAHE0001_MDF (texture beahe0001.bmp) — get
    // mistaken for a Luclin face region, building bogus "2hesk{F}{N}" texture names
    // that don't exist (untextured white head) and running the humanoid hair/face
    // geometry split on non-humanoid heads (collapsed/detached head). See issue #26.
    if code.is_empty() || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some(code.to_string())
}

/// Resolve `name` to a PNG blob from `pfs`, trying the name as referenced and
/// then the stem with each texture extension EQ is known to ship (`.dds`,
/// `.bmp`, `.png`) — WLD material references routinely name the wrong one.
///
/// `Ok(None)` means no candidate exists in this archive; the caller is free to
/// try another archive. `Err` means a candidate *was* present but could not be
/// read or decoded — a broken asset, never silently downgraded to "no texture".
pub(crate) fn load_texture_from_archive(
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
    name: &str,
    alpha_mode: AlphaMode,
) -> Result<Option<Vec<u8>>> {
    let lower = name.to_lowercase();
    let stem = lower
        .strip_suffix(".dds")
        .or_else(|| lower.strip_suffix(".bmp"))
        .or_else(|| lower.strip_suffix(".png"))
        .unwrap_or(&lower);

    // A present-but-undecodable candidate is a broken asset: keep looking for a
    // good sibling, but if none turns up, surface that failure rather than
    // `Ok(None)` (which the caller reads as "texture genuinely absent").
    let mut broken: Option<anyhow::Error> = None;
    let candidates = std::iter::once(lower.clone())
        .chain([".dds", ".bmp", ".png"].into_iter().map(|ext| format!("{stem}{ext}")));
    for filename in candidates {
        match try_load_image(pfs, &filename, alpha_mode) {
            Ok(Some(png)) => return Ok(Some(png)),
            Ok(None) => {}
            Err(e) if broken.is_none() => broken = Some(e),
            Err(_) => {}
        }
    }
    broken.map_or(Ok(None), Err)
}

/// Decode a texture blob and re-encode it as a PNG, honoring EQ's per-material
/// alpha conventions (masked keys out palette index 0; blended bakes opacity into
/// the alpha channel).
///
/// Every decode or encode failure is an `Err`: a blob that is present in an
/// archive but cannot be turned into a texture is a broken asset, not a
/// texture-less material. The old `try_load_image` funnelled every one of these
/// through `.ok()?`, so a corrupt DDS silently became an untextured primitive
/// and the resulting `.glb` still baked (issue #50 asked for the opposite).
pub(crate) fn encode_texture_png(
    data: &[u8],
    alpha_mode: AlphaMode,
    name: &str,
) -> Result<Vec<u8>> {
    let policy = if alpha_mode == AlphaMode::Masked {
        TextureDecodePolicy::PaletteIndexZero
    } else {
        TextureDecodePolicy::PreserveRgba
    };
    let mut rgba =
        decode_texture_rgba(data, policy, name, TextureDecodeProfile::Legacy)?.into_rgba8();
    if let AlphaMode::Blend(permille) = alpha_mode {
        let scale = permille as f32 / 1000.0;
        for px in rgba.pixels_mut() {
            px[3] = (px[3] as f32 * scale).round().clamp(0.0, 255.0) as u8;
        }
    }
    encode_texture_rgba_png(&image::DynamicImage::ImageRgba8(rgba), name)
}
/// Read `filename` from `pfs` and re-encode it as a PNG. `Ok(None)` means the
/// file is simply not in this archive — a normal miss the caller retries with a
/// different extension or a different archive. `Err` means the file *is* present
/// but could not be read or decoded.
fn try_load_image(
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
    filename: &str,
    alpha_mode: AlphaMode,
) -> Result<Option<Vec<u8>>> {
    let Some(data) = pfs
        .get(filename)
        .with_context(|| format!("read {filename} from archive"))?
    else {
        return Ok(None);
    };
    encode_texture_png(&data, alpha_mode, filename).map(Some)
}

#[cfg(test)]
fn decode_bmp_keyed(data: &[u8]) -> Option<image::RgbaImage> {
    texture::legacy_keyed_bmp(data)
}

/// A skeletal bind pose: world-space matrix per bone (indexed by dag index), in
/// EQ native coordinate space (Z-up). Built by walking the HierarchicalSpriteDef
/// dag tree and composing each bone's local transform (frame 0 of its TrackDef)
/// with its parent's world transform.
struct BindPose {
    world: Vec<Mat4>,
}

/// Resolve a dag's TrackDef (the per-bone transform) by following
/// dag.track_reference (1-based fragment index) -> Track (0x13) -> TrackDef (0x12).
fn dag_track_def<'a>(doc: &'a WldDoc, dag: &Dag) -> Option<&'a TrackDef> {
    if dag.track_reference == 0 {
        return None;
    }
    let track = doc
        .at((dag.track_reference - 1) as usize)?
        .as_any()
        .downcast_ref::<Track>()?;
    doc.get(&track.reference)
}

/// Decode a single animation frame (translation, rotation) in EQ-native space.
/// New-format (FrameTransform): rotation quaternion = (x,y,z,denominator) normalized,
/// translation = shift_xyz / shift_denominator. Legacy format stores floats directly.
fn frame_trs(td: &TrackDef, frame: usize) -> (Vec3, Quat) {
    if let Some(frames) = &td.frame_transforms {
        if let Some(f) = frames.get(frame).or_else(|| frames.first()) {
            // `rotate_denominator` is the quaternion's W component, and it can legitimately be 0 —
            // that's a valid 180° rotation (W=0), NOT identity. The old `if denominator != 0` guard
            // silently dropped those flips: the wolf's rear hind-leg-top bones store raw x/y
            // numerators with W=0, so they came out un-rotated and the whole rear half rendered
            // inverted/upside-down (eqoxide#40). Only fall back to identity when ALL four components
            // are 0 (an unnormalizable, genuinely-absent rotation).
            let rot = {
                let q = Quat::from_xyzw(
                    f.rotate_x_numerator as f32,
                    f.rotate_y_numerator as f32,
                    f.rotate_z_numerator as f32,
                    f.rotate_denominator as f32,
                );
                if q.length_squared() > 1e-12 { q.normalize() } else { Quat::IDENTITY }
            };
            let trans = if f.shift_denominator != 0 {
                let d = f.shift_denominator as f32;
                Vec3::new(
                    f.shift_x_numerator as f32 / d,
                    f.shift_y_numerator as f32 / d,
                    f.shift_z_numerator as f32 / d,
                )
            } else {
                Vec3::ZERO
            };
            return (trans, rot);
        }
    }
    if let Some(frames) = &td.legacy_frame_transforms {
        if let Some(f) = frames.get(frame).or_else(|| frames.first()) {
            let rot = Quat::from_xyzw(f.rotate_x, f.rotate_y, f.rotate_z, f.rotate_w).normalize();
            let trans = if f.shift_denominator != 0.0 {
                Vec3::new(
                    f.shift_x_numerator / f.shift_denominator,
                    f.shift_y_numerator / f.shift_denominator,
                    f.shift_z_numerator / f.shift_denominator,
                )
            } else {
                Vec3::ZERO
            };
            return (trans, rot);
        }
    }
    (Vec3::ZERO, Quat::IDENTITY)
}

/// Build the local (relative-to-parent) bind transform from frame 0 of a TrackDef.
fn track_local_matrix(td: &TrackDef) -> Mat4 {
    let (t, r) = frame_trs(td, 0);
    Mat4::from_rotation_translation(r, t)
}

fn walk_dag(
    doc: &WldDoc,
    dags: &[Dag],
    idx: usize,
    parent: Mat4,
    world: &mut [Mat4],
    visited: &mut [bool],
) {
    if idx >= dags.len() || visited[idx] {
        return;
    }
    visited[idx] = true;
    let local = dag_track_def(doc, &dags[idx])
        .map(track_local_matrix)
        .unwrap_or(Mat4::IDENTITY);
    let w = parent * local;
    world[idx] = w;
    for &child in &dags[idx].sub_dags {
        walk_dag(doc, dags, child as usize, w, world, visited);
    }
}

/// Build the bind pose from the first HierarchicalSpriteDef in the document.
fn build_bind_pose(doc: &WldDoc) -> Option<BindPose> {
    let skel = doc.fragment_iter::<HierarchicalSpriteDef>().next()?;
    let n = skel.dags.len();
    if n == 0 {
        return None;
    }
    let mut world = vec![Mat4::IDENTITY; n];
    let mut visited = vec![false; n];
    walk_dag(doc, &skel.dags, 0, Mat4::IDENTITY, &mut world, &mut visited);
    if std::env::var("DEBUG_SKEL").is_ok() {
        let unreached: Vec<usize> = (0..n).filter(|&i| !visited[i]).collect();
        eprintln!(
            "  [skel] {} dags, {} unreached from root: {:?}",
            n,
            unreached.len(),
            unreached
        );
    }
    Some(BindPose { world })
}

/// Pose a skinned mesh into model space using the bind pose. Returns Y-up
/// positions and normals (matching libeq's high-level convention, which swaps
/// EQ Z-up to glTF Y-up). Returns None for non-skinned meshes (zone geometry).
/// Flag placeholder/degenerate vertices. A handful of vertices in some character
/// meshes are assigned to non-rendering attachment bones (weapon/shield mount
/// points) and sit at extreme positions, producing a stray triangle that wrecks
/// the bounding box (which in turn breaks the renderer's auto-scaling). Flag any
/// vertex whose distance from the median vertex position is a gross outlier,
/// relative to the model's own scale so large creatures aren't harmed.
fn detect_outliers(positions: &[[f32; 3]]) -> Vec<bool> {
    let n = positions.len();
    if n < 8 {
        return vec![false; n];
    }
    let median = |axis: usize| -> f32 {
        let mut vals: Vec<f32> = positions.iter().map(|p| p[axis]).collect();
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap());
        vals[vals.len() / 2]
    };
    let c = [median(0), median(1), median(2)];
    let mut dists: Vec<f32> = positions
        .iter()
        .map(|p| {
            let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        })
        .collect();
    let mut sorted = dists.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median_dist = sorted[sorted.len() / 2];
    let threshold = (median_dist * 6.0).max(4.0);
    dists.iter_mut().map(|d| *d > threshold).collect()
}

fn pose_skinned_mesh(
    frag: &DmSpriteDef2,
    bind: &BindPose,
) -> Option<(Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<bool>)> {
    if frag.skin_assignment_groups.is_empty() {
        return None;
    }
    let scale = 1.0 / ((1u32 << frag.scale) as f32);

    // Expand (count, bone_index) groups into a per-vertex bone index.
    let mut vbone: Vec<usize> = Vec::with_capacity(frag.positions.len());
    for (count, bone) in &frag.skin_assignment_groups {
        for _ in 0..*count {
            vbone.push(*bone as usize);
        }
    }
    let last = vbone.last().copied().unwrap_or(0);
    while vbone.len() < frag.positions.len() {
        vbone.push(last);
    }

    let nbones = bind.world.len();
    if std::env::var("DEBUG_SKEL").is_ok() {
        let max_bone = frag.skin_assignment_groups.iter().map(|g| g.1).max().unwrap_or(0);
        eprintln!(
            "  [skel] mesh skin groups={} max_bone_idx={} nbones={} total_assigned={}",
            frag.skin_assignment_groups.len(),
            max_bone,
            nbones,
            vbone.len()
        );
    }
    let mut positions = Vec::with_capacity(frag.positions.len());
    let mut normals = Vec::with_capacity(frag.positions.len());
    let debug = std::env::var("DEBUG_SKEL").is_ok();
    for (i, p) in frag.positions.iter().enumerate() {
        let b = vbone[i].min(nbones - 1);
        let m = bind.world[b];
        let v = Vec3::new(p.0 as f32 * scale, p.1 as f32 * scale, p.2 as f32 * scale);
        let w = m.transform_point3(v);
        if debug && (v.length() > 4.0 || w.length() > 6.0) {
            let bt = m.w_axis.truncate();
            eprintln!(
                "    [vtx {}] bone={} raw=({:.2},{:.2},{:.2}) |raw|={:.2} posed=({:.2},{:.2},{:.2}) bone_translation=({:.2},{:.2},{:.2})",
                i, b, v.x, v.y, v.z, v.length(), w.x, w.y, w.z, bt.x, bt.y, bt.z
            );
        }
        positions.push([w.x, w.z, w.y]);

        let n = frag
            .vertex_normals
            .get(i)
            .map(|n| Vec3::new(n.0 as f32 / 127.0, n.1 as f32 / 127.0, n.2 as f32 / 127.0))
            .unwrap_or(Vec3::Y);
        let nw = m.transform_vector3(n).normalize_or_zero();
        normals.push([nw.x, nw.z, nw.y]);
    }
    let outliers = detect_outliers(&positions);
    if debug {
        let n_out = outliers.iter().filter(|&&o| o).count();
        if n_out > 0 {
            eprintln!("    [skel] flagged {} outlier (placeholder) vert(s)", n_out);
        }
    }
    Some((positions, normals, outliers))
}

/// Rich skeleton: per-bone parent, rest-local transform (translation+rotation),
/// world bind matrix, and the bone's base track name (used to build the names of
/// animated tracks).
struct Skel {
    #[allow(dead_code)]
    parent: Vec<Option<usize>>,
    local_t: Vec<Vec3>,
    local_r: Vec<Quat>,
    world: Vec<Mat4>,
    base_track: Vec<String>,
    children: Vec<Vec<usize>>,
}

fn build_skel(doc: &WldDoc, code: Option<&str>) -> Option<Skel> {
    let skel = match code {
        // Pick the skeleton whose name starts with the model code (e.g. "BEA_HS_DEF").
        Some(c) => doc.fragment_iter::<HierarchicalSpriteDef>().find(|s| {
            doc.get_string(s.name_reference)
                .map(|n| n.starts_with(c))
                .unwrap_or(false)
        })?,
        None => doc.fragment_iter::<HierarchicalSpriteDef>().next()?,
    };
    let n = skel.dags.len();
    if n == 0 {
        return None;
    }
    let mut parent = vec![None; n];
    let mut local_t = vec![Vec3::ZERO; n];
    let mut local_r = vec![Quat::IDENTITY; n];
    let mut world = vec![Mat4::IDENTITY; n];
    let mut base_track = vec![String::new(); n];
    let mut children = vec![Vec::new(); n];

    for (i, dag) in skel.dags.iter().enumerate() {
        if let Some(td) = dag_track_def(doc, dag) {
            let (t, r) = frame_trs(td, 0);
            local_t[i] = t;
            local_r[i] = r;
        }
        // The bone's base track name (e.g. "DWMPEBIP01_TRACK").
        if dag.track_reference > 0 {
            if let Some(track) = doc
                .at((dag.track_reference - 1) as usize)
                .and_then(|f| f.as_any().downcast_ref::<Track>())
            {
                base_track[i] = doc.get_string(track.name_reference).unwrap_or("").to_string();
            }
        }
        for &c in &dag.sub_dags {
            let c = c as usize;
            if c < n {
                children[i].push(c);
                parent[c] = Some(i);
            }
        }
    }

    // Compute world bind matrices by walking from the root (index 0).
    let mut visited = vec![false; n];
    let mut stack = vec![(0usize, Mat4::IDENTITY)];
    while let Some((idx, parent_world)) = stack.pop() {
        if idx >= n || visited[idx] {
            continue;
        }
        visited[idx] = true;
        let w = parent_world * Mat4::from_rotation_translation(local_r[idx], local_t[idx]);
        world[idx] = w;
        for &c in &children[idx] {
            stack.push((c, w));
        }
    }

    Some(Skel {
        parent,
        local_t,
        local_r,
        world,
        base_track,
        children,
    })
}

/// One animation clip: a 3-char EQ code (e.g. "L01") plus, per bone, an optional
/// list of per-frame (translation, rotation) transforms in EQ-native space.
struct Anim {
    code: String,
    frame_ms: u32,
    /// Indexed by bone; None means the bone has no track in this clip (holds rest).
    bones: Vec<Option<Vec<(Vec3, Quat)>>>,
}

/// Resolve a Track (0x13) fragment by exact name, then its TrackDef (0x12).
fn track_def_by_name<'a>(doc: &'a WldDoc, name: &str) -> Option<(&'a Track, &'a TrackDef)> {
    for t in doc.fragment_iter::<Track>() {
        if doc.get_string(t.name_reference) == Some(name) {
            if let Some(td) = doc.get(&t.reference) {
                return Some((t, td));
            }
        }
    }
    None
}

/// Discover all animation clips by scanning Track names for a leading 3-char code
/// and matching them to each bone's base track name.
fn gather_anims(doc: &WldDoc, skel: &Skel) -> Vec<Anim> {
    use std::collections::{BTreeSet, HashMap};
    // Map each bone's base track name -> bone index. Animated tracks are named
    // <animCode><baseTrackName>; the code length varies (3 chars on classic
    // global_chr models, e.g. "C01"; 4 chars on Luclin high-res, e.g. "C01A").
    // So detect by suffix-matching the (longest) base track name rather than
    // assuming a fixed code length.
    let mut base_to_bone: HashMap<&str, usize> = HashMap::new();
    for (i, b) in skel.base_track.iter().enumerate() {
        if !b.is_empty() {
            base_to_bone.insert(b.as_str(), i);
        }
    }
    // Longest base names first so e.g. "SKEPE_TRACK" wins over "SKE_TRACK".
    let mut bases_by_len: Vec<&str> = base_to_bone.keys().copied().collect();
    bases_by_len.sort_by_key(|b| std::cmp::Reverse(b.len()));

    let is_code = |code: &str| -> bool {
        let len = code.len();
        if !(3..=4).contains(&len) {
            return false;
        }
        let cb = code.as_bytes();
        // letter, digit, digit, [optional letter]
        cb[0].is_ascii_alphabetic()
            && cb[1].is_ascii_digit()
            && cb[2].is_ascii_digit()
            && (len == 3 || (len == 4 && cb[3].is_ascii_alphabetic()))
    };

    let mut codes: BTreeSet<String> = BTreeSet::new();
    for t in doc.fragment_iter::<Track>() {
        let name = match doc.get_string(t.name_reference) {
            Some(n) => n,
            None => continue,
        };
        for b in &bases_by_len {
            if name.len() > b.len() && name.ends_with(b) {
                let code = &name[..name.len() - b.len()];
                if is_code(code) {
                    codes.insert(code.to_string());
                }
                break;
            }
        }
    }

    if std::env::var("DEBUG_SKEL").is_ok() {
        eprintln!(
            "  [anim] base_names={} codes_found={}: {:?}",
            base_to_bone.len(),
            codes.len(),
            codes.iter().take(20).collect::<Vec<_>>()
        );
    }
    let mut anims = Vec::new();
    for code in codes {
        let mut bones: Vec<Option<Vec<(Vec3, Quat)>>> = vec![None; skel.base_track.len()];
        let mut frame_ms = 100u32;
        for (i, base) in skel.base_track.iter().enumerate() {
            if base.is_empty() {
                continue;
            }
            let anim_name = format!("{}{}", code, base);
            if let Some((track, td)) = track_def_by_name(doc, &anim_name) {
                let fc = td.frame_count.max(1) as usize;
                let frames: Vec<(Vec3, Quat)> = (0..fc).map(|f| frame_trs(td, f)).collect();
                bones[i] = Some(frames);
                if let Some(s) = track.sleep {
                    if s > 0 {
                        frame_ms = s;
                    }
                }
            }
        }
        if bones.iter().any(|b| b.is_some()) {
            anims.push(Anim {
                code,
                frame_ms,
                bones,
            });
        }
    }

    // Repair degenerate clips (eqoxide_asset_server#27). Some source models animate only the ROOT
    // for a locomotion clip: the gnoll (GNN) has an L01 (walk) track for GNN_TRACK but none for any
    // limb, so gnoll/orc/goblin/kobold/grimling etc. T-pose and float while walking. When a clip
    // animates far fewer bones than the model's richest clips, fill it wholesale from a sibling —
    // preferring the same locomotion family (L02 run for an L01 walk), else the richest clip — so
    // the limbs move. Whole-clip copy keeps every bone on one consistent frame timeline (no desync).
    let animated = |a: &Anim| a.bones.iter().filter(|b| b.is_some()).count();
    let max_bones = anims.iter().map(&animated).max().unwrap_or(0);
    if max_bones > 2 {
        let threshold = (max_bones / 4).max(2); // < 25% of the richest clip = degenerate
        // Snapshot healthy clips as donor candidates (code, frame_ms, bones).
        let donors: Vec<(String, u32, Vec<Option<Vec<(Vec3, Quat)>>>)> = anims
            .iter()
            .filter(|a| animated(a) >= threshold)
            .map(|a| (a.code.clone(), a.frame_ms, a.bones.clone()))
            .collect();
        for a in anims.iter_mut() {
            let n = animated(a);
            if n >= threshold {
                continue;
            }
            let pick = donors
                .iter()
                .filter(|(c, ..)| c.as_bytes().first() == a.code.as_bytes().first())
                .max_by_key(|(_, _, b)| b.iter().filter(|x| x.is_some()).count())
                .or_else(|| donors.iter().max_by_key(|(_, _, b)| b.iter().filter(|x| x.is_some()).count()));
            if let Some((dcode, dms, dbones)) = pick {
                tracing::info!(
                    "anim: repaired degenerate clip {} ({} joints) from sibling {} ({} joints)",
                    a.code, n, dcode, dbones.iter().filter(|x| x.is_some()).count()
                );
                a.frame_ms = *dms;
                a.bones = dbones.clone();
            }
        }
    }
    anims
}

/// The 3-char EQ model code of a skeleton (e.g. "DAM"), taken from the leading
/// chars of a bone's base-track name (`DAM_TRACK`, `DAMPEBIP01_TRACK`, ...).
fn skel_model_code(skel: &Skel) -> Option<String> {
    skel.base_track.iter().find(|b| b.len() >= 3).map(|b| b[..3].to_string())
}

/// A handful of human-like reskin races ship a `_chr.s3d` with the mesh + bind
/// pose but NO animation tracks; the Titanium client animates them from a base
/// race with an identical skeleton. Maps a model code to its
/// `(donor archive filename, donor model code)`. Bones match across the two by
/// name once the 3-char model code is stripped (verified: only the cosmetic
/// hair-point leaf differs, which simply holds its bind pose).
fn anim_donor(code: &str) -> Option<(&'static str, &'static str)> {
    match code.to_ascii_uppercase().as_str() {
        "DAM" | "HIM" | "HAM" | "ERM" => Some(("globalhum_chr.s3d", "HUM")), // -> Human male
        "DAF" | "HIF" | "HAF" | "ERF" => Some(("globalhuf_chr.s3d", "HUF")), // -> Human female
        _ => None,
    }
}

/// Borrow animation clips for a skeleton that has none, from its donor race's
/// archive (see [`anim_donor`]). Donor clips are re-indexed onto the target
/// skeleton by matching bone names with the 3-char model code stripped. Returns
/// an empty vec when there is no donor or the donor archive can't be read.
fn borrow_anims(input: &Path, target: &Skel) -> Vec<Anim> {
    let Some(code) = skel_model_code(target) else { return Vec::new() };
    let Some((donor_file, _donor_code)) = anim_donor(&code) else { return Vec::new() };
    let Some(donor_path) = input.parent().map(|p| p.join(donor_file)) else { return Vec::new() };

    let file = match fs::File::open(&donor_path) {
        Ok(f) => f,
        Err(_) => {
            tracing::warn!("anim donor {} missing — {} will have no animations", donor_path.display(), code);
            return Vec::new();
        }
    };
    let mut pfs = match libeq_pfs::PfsReader::open(file) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let names = match pfs.filenames() {
        Ok(n) => n,
        Err(_) => return Vec::new(),
    };
    for wld_name in names.iter().filter(|f| f.to_lowercase().ends_with(".wld")) {
        let bytes = match pfs.get(wld_name) {
            Ok(Some(b)) => b,
            _ => continue,
        };
        let doc = match WldDoc::parse(&bytes) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let donor_skel = match build_skel(&doc, None) {
            Some(s) => s,
            None => continue,
        };
        let donor_anims = gather_anims(&doc, &donor_skel);
        if donor_anims.is_empty() {
            continue;
        }
        // donor bone suffix (code stripped) -> donor bone index
        let donor_by_suffix: HashMap<&str, usize> = donor_skel.base_track.iter().enumerate()
            .filter(|(_, b)| b.len() > 3)
            .map(|(j, b)| (&b[3..], j))
            .collect();
        // target bone i -> donor bone j (same code-stripped suffix)
        let map: Vec<Option<usize>> = target.base_track.iter()
            .map(|b| if b.len() > 3 { donor_by_suffix.get(&b[3..]).copied() } else { None })
            .collect();

        let matched = map.iter().filter(|m| m.is_some()).count();
        let remapped: Vec<Anim> = donor_anims.into_iter().map(|a| {
            let mut bones: Vec<Option<Vec<(Vec3, Quat)>>> = vec![None; target.base_track.len()];
            for (i, donor_j) in map.iter().enumerate() {
                if let Some(j) = donor_j {
                    bones[i] = a.bones.get(*j).cloned().flatten();
                }
            }
            Anim { code: a.code, frame_ms: a.frame_ms, bones }
        }).collect();
        tracing::info!("{} borrowed {} anim clips from {} ({}/{} bones matched)",
            code, remapped.len(), donor_file, matched, target.base_track.len());
        return remapped;
    }
    Vec::new()
}

/// Animation-only companion archives: a `.s3d` that carries extra animation Tracks for a model
/// whose skeleton + mesh live in a DIFFERENT archive. Maps a 3-char model code to that archive's
/// filename (looked up next to the model's own archive).
///
/// `SKE` (skeleton) is the case that motivated this (eqoxide#704): `globalske_chr2.s3d` holds the
/// melee-swing / damage-reaction / spell clips (`C05A/B`, `D02A/B`, `T05A/B`) and nothing else — no
/// HierarchicalSpriteDef, no mesh. Its bone track names match the 47-bone `SKE_HS_DEF` skeleton in
/// `global6_chr.s3d`; without this merge the baked skeleton has no combat clip at all.
///
/// This is NOT [`borrow_anims`]: that one *substitutes* a whole clip set for a model that has none.
/// A supplement is *appended* to a model's own clips.
fn anim_supplement(code: &str) -> Option<&'static str> {
    match code.to_ascii_uppercase().as_str() {
        "SKE" => Some("globalske_chr2.s3d"),
        _ => None,
    }
}

/// Fraction of the target skeleton's tracked bones the supplement's **best-covering clip** must
/// animate before we accept the supplement. The test is per-ARCHIVE — one `max` over its clips —
/// not per-clip: the question it answers is "is this supplement keyed to this rig at all?", and a
/// supplement that is keyed to the rig is taken whole, including any legitimately sparse clip.
///
/// The supplement is keyed to one specific rig; dropped onto a same-code rig with different
/// bone names it would match a handful of bones and produce a clip that twitches one limb while the
/// rest of the body holds its bind pose. `globalske_chr2.s3d` covers 46/47 of the 47-bone rig
/// (0.98) and 4/25 of the 25-bone one (0.16), so half separates them with room to spare. Those two
/// numbers are the only calibration this threshold has — `SKE` is the only model with a supplement.
const SUPPLEMENT_MIN_BONE_COVERAGE: f32 = 0.5;

/// Append the clips from this model's animation-only companion archive (see [`anim_supplement`])
/// to `anims`, in place. Clips are read with the model's OWN already-built [`Skel`], so tracks bind
/// by the same base-track-name rule as the primary archive — no bone remapping.
///
/// Silently does nothing when the model has no supplement, the file is absent/unreadable, the
/// supplement yields no clips, or its best-covering clip animates too few of the skeleton's bones
/// ([`SUPPLEMENT_MIN_BONE_COVERAGE`]). Codes already present in `anims` are not overwritten.
fn merge_supplement_anims(input: &Path, skel: &Skel, anims: &mut Vec<Anim>) {
    let Some(code) = skel_model_code(skel) else { return };
    let Some(sup_file) = anim_supplement(&code) else { return };
    let Some(sup_path) = input.parent().map(|p| p.join(sup_file)) else { return };

    let Ok(file) = fs::File::open(&sup_path) else {
        tracing::warn!("anim supplement {} missing — {code} will have no combat clips", sup_path.display());
        return;
    };
    let Ok(mut pfs) = libeq_pfs::PfsReader::open(file) else { return };
    let Ok(names) = pfs.filenames() else { return };

    // Bones the primary skeleton actually has a base track for — the denominator for coverage
    // (bones with no base track can never be animated by ANY archive, so they must not count
    // against the supplement).
    let tracked = skel.base_track.iter().filter(|b| !b.is_empty()).count();
    if tracked == 0 { return }

    let existing: std::collections::HashSet<String> = anims.iter().map(|a| a.code.clone()).collect();
    for wld_name in names.iter().filter(|f| f.to_lowercase().ends_with(".wld")) {
        let Ok(Some(bytes)) = pfs.get(wld_name) else { continue };
        let Ok(doc) = WldDoc::parse(&bytes) else { continue };
        let sup_anims = gather_anims(&doc, skel);
        if sup_anims.is_empty() { continue }

        let best = sup_anims.iter().map(|a| a.bones.iter().filter(|b| b.is_some()).count()).max().unwrap_or(0);
        let coverage = best as f32 / tracked as f32;
        if coverage < SUPPLEMENT_MIN_BONE_COVERAGE {
            tracing::warn!(
                "anim supplement {sup_file} matches only {best}/{tracked} of {code}'s bones \
                 ({:.0}%) — skipping (wrong skeleton variant?)", coverage * 100.0
            );
            return;
        }
        let added: Vec<&str> = sup_anims.iter()
            .map(|a| a.code.as_str())
            .filter(|c| !existing.contains(*c))
            .collect();
        tracing::info!(
            "{code} merged {} supplement clip(s) from {sup_file} ({best}/{tracked} bones): {}",
            added.len(), added.join(",")
        );
        anims.extend(sup_anims.into_iter().filter(|a| !existing.contains(&a.code)));
        return;
    }
}

/// Map an EQ animation code (first 3 chars, e.g. "L01") to a semantic keyword so
/// the renderer's name-substring clip selection ("idle"/"walk"/"run"/...) works.
/// Standard EQ WLD locomotion/passive codes.
fn anim_label(code3: &str) -> Option<&'static str> {
    Some(match code3 {
        "L01" => "walk",
        "L02" => "run",
        "L03" => "jump_run",
        "L04" => "fall",
        "L05" => "duckwalk",
        // Swim codes corrected against the RoF2 client's own animation-name table (confirmed
        // against the native RoF2 client's animation-name mapping): L06 is
        // CROUCH WALK (not swim), L08 is CROUCH — a land squat that was mislabeled "swim_idle" and
        // made a treading character look like it kept trying to sit down; the real forward swim is
        // P06 (SWIM FORWD) and the real tread-water/idle-in-water is L09 (TREAD WATER).
        "L06" => "duckwalk",
        // L07 is CLIMB, not a backward walk. Same class of mislabel as L06/L08 above, and
        // settled the same way — by checking the animation rather than trusting the name.
        // Forward kinematics across `L07A` in `humanoid.glb`: the hands rise ABOVE the head
        // twice per cycle (peak +0.97u past the head, at t=0.00 and t=0.52 — alternating
        // hand-over-hand reach) while the pelvis travels 0.31u in total, and the hands travel
        // further than the feet (1.47 vs 1.05). A backward walk rocks the pelvis and never
        // lifts a hand past the shoulders. The clip was then watched directly and confirmed
        // by eye as a ladder climb. `eq_kb/animation-codes.md` had this right all along, and
        // lists no confirmed retail code for backward walking at all — so the old "walk_back"
        // was not merely the wrong name for this clip, it named a motion EQ may not ship.
        //
        // eqoxide consumes this as the "climbing" action for ladder ascent (eqoxide#309). That
        // side matches on the animation CODE (`l07a`) as well as this keyword, so already-baked
        // assets carrying the old label keep working and a re-bake is an improvement, not a
        // requirement.
        "L07" => "climb",
        "L08" => "crouch",
        "L09" => "swim_idle",
        "P01" => "idle_neutral",
        "P02" => "sit",
        "P03" => "crouch",
        "P05" => "kneel",
        "P06" => "swim",
        // P07 has no name in the RoF2 client's table — leave it unmapped rather than guess "swim_idle".
        // Only O01/O02 are the standing idle fidgets ("standby"/"standby2"). O03 is NOT a standing
        // idle — it's a low crouched/looting pose (~knee height), so it must not carry the "idle"
        // label (the client's idle cycle selects clips by the "idle" substring). Confirmed against
        // the Titanium client + EQEmu animation map (no "standby3").
        "O01" | "O02" => "idle",
        "O03" => "looting",
        c if c.starts_with('C') => "combat",
        "D05" => "death",
        c if c.starts_with('D') => "hit",
        c if c.starts_with('S') => "social",
        c if c.starts_with('T') => "emote",
        _ => return None,
    })
}

/// Per-vertex skin data plus EQ-space bind-pose geometry for one mesh.
struct SkinnedGeo {
    positions: Vec<[f32; 3]>, // EQ-native (z-up) bind pose, model space
    normals: Vec<[f32; 3]>,   // EQ-native
    joints: Vec<u16>,         // assigned bone index per vertex
    outliers: Vec<bool>,
}

fn gather_skinned_geo(frag: &DmSpriteDef2, skel: &Skel) -> Option<SkinnedGeo> {
    if frag.skin_assignment_groups.is_empty() {
        return None;
    }
    let scale = 1.0 / ((1u32 << frag.scale) as f32);
    let mut vbone: Vec<usize> = Vec::with_capacity(frag.positions.len());
    for (count, bone) in &frag.skin_assignment_groups {
        for _ in 0..*count {
            vbone.push(*bone as usize);
        }
    }
    let last = vbone.last().copied().unwrap_or(0);
    while vbone.len() < frag.positions.len() {
        vbone.push(last);
    }

    let nbones = skel.world.len();
    let mut positions = Vec::with_capacity(frag.positions.len());
    let mut normals = Vec::with_capacity(frag.positions.len());
    let mut joints = Vec::with_capacity(frag.positions.len());
    // For outlier detection we evaluate the (swapped) posed positions just like the
    // static path, so the same robust threshold applies.
    let mut posed_for_outlier = Vec::with_capacity(frag.positions.len());
    for (i, p) in frag.positions.iter().enumerate() {
        let b = vbone[i].min(nbones - 1);
        let v = Vec3::new(p.0 as f32 * scale, p.1 as f32 * scale, p.2 as f32 * scale);
        let w = skel.world[b].transform_point3(v);
        positions.push([w.x, w.y, w.z]); // EQ-native bind pose
        posed_for_outlier.push([w.x, w.z, w.y]);
        let n = frag
            .vertex_normals
            .get(i)
            .map(|n| Vec3::new(n.0 as f32 / 127.0, n.1 as f32 / 127.0, n.2 as f32 / 127.0))
            .unwrap_or(Vec3::Y);
        let nw = skel.world[b].transform_vector3(n).normalize_or_zero();
        normals.push([nw.x, nw.y, nw.z]);
        joints.push(b as u16);
    }
    let outliers = detect_outliers(&posed_for_outlier);
    Some(SkinnedGeo {
        positions,
        normals,
        joints,
        outliers,
    })
}

/// Per-bone classification of a Luclin character skeleton for hair/face splitting.
/// `head[b]` — bone `b` is the head bone (`{RACE}HEHEAD`); scalp/skull vertices
/// bind ONLY to it. `face[b]` — bone `b` is a facial-animation bone (`{RACE}FA*`:
/// eyelids, brows, nose, jaw, lips); facial-skin vertices bind to these.
/// Identified from each bone's base track name (e.g. `HUFHEHEAD_TRACK`).
struct HeadBones {
    head: Vec<bool>,
    face: Vec<bool>,
}

fn head_bones(skel: &Skel, race_code: &str) -> HeadBones {
    let uc = race_code.to_uppercase();
    let head_pat = format!("{uc}HEHEAD");
    let face_pat = format!("{uc}FA");
    HeadBones {
        head: skel.base_track.iter().map(|t| t.contains(&head_pat)).collect(),
        face: skel.base_track.iter().map(|t| t.contains(&face_pat)).collect(),
    }
}

/// Split a head region's triangles into painted-hair scalp vs facial skin.
/// A triangle whose three vertices all bind to the head bone is scalp — the part
/// of the region the artists painted hair onto, tinted by haircolor at runtime.
/// Any triangle touching a facial bone (brows, lids, nose, jaw, lips) is skin.
/// Returns `(hair_idxs, face_idxs)`.
fn split_hair_face(idxs: &[u32], joints: &[u16], bones: &HeadBones) -> (Vec<u32>, Vec<u32>) {
    let mut hair = Vec::new();
    let mut face = Vec::new();
    for tri in idxs.chunks_exact(3) {
        let all_head = tri.iter().all(|&gi| {
            bones.head.get(joints[gi as usize] as usize).copied().unwrap_or(false)
        });
        if all_head {
            hair.extend_from_slice(tri);
        } else {
            face.extend_from_slice(tri);
        }
    }
    (hair, face)
}

fn convert_s3d_to_glb_skinned(input: &Path, output: &Path, model_code: Option<&str>) -> Result<()> {
    let file = fs::File::open(input)
        .with_context(|| format!("failed to open {}", input.display()))?;
    let mut pfs = libeq_pfs::PfsReader::open(file)?;
    let filenames: Vec<String> = pfs.filenames()?;
    let wld_files: Vec<String> = filenames
        .iter()
        .filter(|f| f.to_lowercase().ends_with(".wld"))
        .cloned()
        .collect();

    for wld_name in &wld_files {
        let wld_bytes = match pfs.get(wld_name) {
            Ok(Some(b)) => b,
            _ => continue,
        };
        let doc = match WldDoc::parse(&wld_bytes) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let skel = match build_skel(&doc, model_code) {
            Some(s) => s,
            None => continue,
        };
        let mut anims = gather_anims(&doc, &skel);
        // Reskin races (dark/high/half elf, erudite) ship with no animation tracks;
        // borrow them from a base race with the same skeleton.
        if anims.is_empty() {
            anims = borrow_anims(input, &skel);
        }
        // A few models keep some of their clips in an animation-only companion archive; append
        // those to whatever the model's own archive supplied (eqoxide#704).
        merge_supplement_anims(input, &skel, &mut anims);

        // When extracting one model from a multi-model archive, only its meshes
        // (name starts with the code) belong to this skeleton's skin_assignment bones.
        let mesh_belongs = |name: &str| match model_code {
            Some(c) => name.starts_with(c),
            None => true,
        };

        let mut geo_map: HashMap<String, SkinnedGeo> = HashMap::new();
        for frag in doc.fragment_iter::<DmSpriteDef2>() {
            let name = doc.get_string(frag.name_reference).unwrap_or("").to_string();
            if !mesh_belongs(&name) {
                continue;
            }
            if let Some(g) = gather_skinned_geo(frag, &skel) {
                geo_map.insert(name, g);
            }
        }

        let wld = libeq_wld::load(&wld_bytes).map_err(|e| anyhow::anyhow!("{}", e))?;
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut normals: Vec<[f32; 3]> = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        let mut joints: Vec<u16> = Vec::new();
        let mut prims: Vec<PrimitiveData> = Vec::new();
        let mut texture_map: HashMap<String, usize> = HashMap::new();
        let mut materials: Vec<MaterialData> = Vec::new();
        let mut textures: Vec<TextureData> = Vec::new();

        // Race code from archive path (e.g. "elf" from "globalelf_chr.s3d");
        // used to construct head-region texture filenames like elfhesk01.dds.
        let race_code = race_code_from_archive(input).unwrap_or_default();
        let bones = head_bones(&skel, &race_code);
        let player = appearance::player_race(&race_code).is_some();
        let mut eyes: Vec<appearance::Eye> = Vec::new();
        let mut layers: Vec<appearance::Layer> = Vec::new();

        for mesh in wld.meshes() {
            let name = mesh.name().unwrap_or("").to_string();
            let geo = match geo_map.get(&name) {
                Some(g) => g,
                None => continue,
            };
            // Hairline height (EQ-native z-up): the topmost vertex bound to a facial
            // bone (the brow line). Fixed head regions fully on the head bone that sit
            // ABOVE this line (e.g. huf region 2, the sculpted part-line strip across
            // the skull top) are painted hair; ones at/below it (ears) are skin.
            let hairline_up: Option<f32> = geo
                .joints
                .iter()
                .zip(geo.positions.iter())
                .filter(|(j, _)| bones.face.get(**j as usize).copied().unwrap_or(false))
                .map(|(_, p)| p[2])
                .fold(None, |acc: Option<f32>, z| Some(acc.map_or(z, |a| a.max(z))));
            let mesh_uvs = mesh.texture_coordinates();
            let offset = positions.len() as u32;
            for i in 0..geo.positions.len() {
                positions.push(geo.positions[i]);
                normals.push(geo.normals[i]);
                uvs.push(mesh_uvs.get(i).copied().unwrap_or([0.0, 0.0]));
                joints.push(geo.joints[i]);
            }
            for primitive in mesh.primitives() {
                let raw: Vec<u32> = primitive.indices();
                let mut idxs: Vec<u32> = Vec::with_capacity(raw.len());
                for tri in raw.chunks_exact(3) {
                    if tri
                        .iter()
                        .any(|&i| geo.outliers.get(i as usize).copied().unwrap_or(false))
                    {
                        continue;
                    }
                    for &i in tri {
                        idxs.push(i + offset);
                    }
                }
                if idxs.is_empty() {
                    continue;
                }
                let material = primitive.material();
                let mat_name_str = material.name().unwrap_or("");

                // Check if this primitive belongs to one of the 8 Luclin head
                // polygon groups (material pattern {RACE}HE000{N}_MDF, N=1..8).
                //
                // N ∈ {1, 4, 5}: FACE-variant regions (face+scalp, nose bridge, nose
                //   tip for huf; layout varies per race). The RoF2 client swaps their
                //   textures by spawn.face — confirmed in the native client's texture-
                //   selection logic, which resolves the "%sHE%02d%d1_MDF" pattern by
                //   face index — NOT by hairstyle (hairstyle is a
                //   dead actor-attach path for S3D races; no "*_HEAD_HAIR" actor ships).
                //   Emit 8 variants (F=0..7) with texture {race}hesk{F}{N}.dds, each
                //   split into a facial-skin prim ({"eq_face": F}) and a painted-hair
                //   scalp prim ({"eq_face": F, "eq_head_part": "hair"}, runtime-tinted
                //   by haircolor). F=0 is default-visible; F≥1 default-hidden.
                //
                // N ∈ {2, 3, 6, 7, 8}: fixed regions, emitted once with
                //   {race}hesk0{N}.dds. Ones fully on the head bone above the brow
                //   line (huf N=2, the sculpted part-line strip across the skull top)
                //   are painted hair → tagged {"eq_head_part": "hair"} (no eq_face,
                //   always visible, tinted). Ears/teeth/mouth stay untagged skin.
                //
                // All other groups (body/eye): emit normally from the WLD material.
                const SWAPPABLE: [u8; 3] = [1, 4, 5];
                if player {
                    layers.extend(appearance::layers(
                        &wld, &mut pfs, mat_name_str, &idxs,
                        &mut materials, &mut textures, &mut texture_map,
                    )?);
                }
                match (!race_code.is_empty()).then(|| head_region_from_material_name(mat_name_str)).flatten() {
                    Some(n) if SWAPPABLE.contains(&n) => {
                        let (hair_idxs, face_idxs) = split_hair_face(&idxs, &joints, &bones);
                        let mat_tex = material.base_color_texture().and_then(|t| t.source());
                        let mut emitted = 0u8;
                        for f in 0u8..=7 {
                            // Speculative probe: not every race ships all 8 face
                            // variants, so a genuine absence (`Ok(None)`) just
                            // skips that variant. A present-but-broken texture
                            // (`Err`) still aborts the conversion.
                            let (tex_name, tex_idx) = match resolve_head_skin_texture(
                                &mut pfs,
                                &race_code,
                                mat_name_str,
                                mat_tex.as_deref(),
                                n,
                                f,
                                &mut textures,
                                &mut texture_map,
                            )? {
                                Some(hit) => hit,
                                None => {
                                    eprintln!("  head region N={n} face F={f}: no head-skin texture in archive");
                                    continue;
                                }
                            };
                            let mat_idx = materials.len();
                            materials.push(MaterialData {
                                name: tex_name.clone(),
                                texture_idx: Some(tex_idx),
                                base_color: [1.0, 1.0, 1.0, 1.0],
                                alpha_mode: AlphaMode::Opaque,
                                anim: None,
                            });
                            if !face_idxs.is_empty() {
                                let mut extras = serde_json::json!({ "eq_face": f });
                                if f > 0 { extras["eq_default_hidden"] = serde_json::json!(true); }
                                prims.push(PrimitiveData {
                                    indices: face_idxs.clone(),
                                    material_idx: mat_idx,
                                    extras: Some(extras),
                                });
                            }
                            if !hair_idxs.is_empty() {
                                let mut extras = serde_json::json!({ "eq_face": f, "eq_head_part": "hair" });
                                if f > 0 { extras["eq_default_hidden"] = serde_json::json!(true); }
                                prims.push(PrimitiveData {
                                    indices: hair_idxs.clone(),
                                    material_idx: mat_idx,
                                    extras: Some(extras),
                                });
                            }
                            emitted += 1;
                        }
                        eprintln!(
                            "  head region N={} (face-variant): {}/8 faces, {} hair tris + {} skin tris",
                            n, emitted, hair_idxs.len() / 3, face_idxs.len() / 3
                        );
                    }
                    Some(n) => {
                        // Fixed head region: emit once with {race}hesk0{N}.dds
                        // (or, for a race that ships no `hesk` family, the
                        // material's own `{prefix}he000{N}` skin). This region is
                        // always part of the head — a total miss is a hard error,
                        // not an untextured face.
                        let mat_tex = material.base_color_texture().and_then(|t| t.source());
                        let (tex_name, tex_idx) = resolve_head_skin_texture(
                            &mut pfs,
                            &race_code,
                            mat_name_str,
                            mat_tex.as_deref(),
                            n,
                            0,
                            &mut textures,
                            &mut texture_map,
                        )?
                        .with_context(|| {
                            format!(
                                "fixed head region N={n} (material '{mat_name_str}') requires a head-skin \
                                 texture, but none of its candidate names are in the archive"
                            )
                        })?;
                        let mat_idx = materials.len();
                        materials.push(MaterialData {
                            name: tex_name.clone(),
                            texture_idx: Some(tex_idx),
                            base_color: [1.0, 1.0, 1.0, 1.0],
                            alpha_mode: AlphaMode::Opaque,
                            anim: None,
                        });
                        // Painted-hair crown strips: fully head-bone-bound and above the
                        // brow line → tint by haircolor (always visible, no face variants).
                        let pure_head = idxs.iter().all(|&gi| {
                            bones.head.get(joints[gi as usize] as usize).copied().unwrap_or(false)
                        });
                        let centroid_up = idxs.iter().map(|&gi| positions[gi as usize][2]).sum::<f32>()
                            / idxs.len().max(1) as f32;
                        let is_crown = pure_head && hairline_up.is_some_and(|h| centroid_up > h);
                        prims.push(PrimitiveData {
                            indices: idxs,
                            material_idx: mat_idx,
                            extras: is_crown.then(|| serde_json::json!({ "eq_head_part": "hair" })),
                        });
                        eprintln!("  head region N={} (fixed{}): texture '{}'", n, if is_crown { ", crown hair" } else { "" }, tex_name);
                    }
                    None => {
                        // Body or eye group: emit normally from the WLD material.
                        let tex = material.base_color_texture().and_then(|t| t.source());
                        let midx = get_or_create_material(
                            &mut materials,
                            &mut texture_map,
                            &mut textures,
                            &material,
                            tex.as_deref(),
                            &mut pfs,
                        )?;
                        let side = if name.contains("EYE_L") {
                            Some("l")
                        } else {
                            name.contains("EYE_R").then_some("r")
                        };
                        let extras = side.filter(|_| player).map(|side| {
                            eyes.push(appearance::Eye { side, indices: idxs.clone() });
                            serde_json::json!({ "eq_eye": side, "eq_color": 0 })
                        });
                        prims.push(PrimitiveData {
                            indices: idxs,
                            material_idx: midx,
                            extras,
                        });
                    }
                }
            } // end for primitive in mesh.primitives()
        } // end for mesh in wld.meshes()

        if prims.is_empty() {
            anyhow::bail!("no skinned meshes found in {}", input.display());
        }

        eprintln!(
            "  skinned: {} verts, {} prims, {} bones, {} anim clips ({})",
            positions.len(),
            prims.len(),
            skel.world.len(),
            anims.len(),
            anims.iter().map(|a| a.code.as_str()).collect::<Vec<_>>().join(",")
        );
        let body = appearance::Body {
            positions: &positions,
            normals: &normals,
            uvs: &uvs,
            joints: &joints,
        };
        let parts = appearance::collect(
            input, &race_code, &skel, &body, &eyes, &layers, &mut materials, &mut textures, &mut texture_map,
        )?;
        return write_glb_skinned(
            output, &positions, &normals, &uvs, &joints, &prims, &parts, &materials, &textures,
            &skel, &anims,
        );
    }
    anyhow::bail!("no skeleton found in {}", input.display());
}

// ── glTF buffer authoring helpers ────────────────────────────────────────────

fn align4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn add_view(
    buf: &mut Vec<u8>,
    views: &mut Vec<serde_json::Value>,
    bytes: &[u8],
    target: Option<u32>,
) -> usize {
    align4(buf);
    let offset = buf.len();
    buf.extend_from_slice(bytes);
    let mut v = serde_json::json!({
        "buffer": 0,
        "byteOffset": offset,
        "byteLength": bytes.len(),
    });
    if let Some(t) = target {
        v["target"] = serde_json::json!(t);
    }
    views.push(v);
    views.len() - 1
}

fn add_accessor(
    accessors: &mut Vec<serde_json::Value>,
    view: usize,
    component_type: u32,
    count: usize,
    typ: &str,
    minmax: Option<(serde_json::Value, serde_json::Value)>,
) -> usize {
    let mut a = serde_json::json!({
        "bufferView": view,
        "componentType": component_type,
        "count": count,
        "type": typ,
    });
    if let Some((mn, mx)) = minmax {
        a["min"] = mn;
        a["max"] = mx;
    }
    accessors.push(a);
    accessors.len() - 1
}

fn f32x3_bytes(data: &[[f32; 3]]) -> Vec<u8> {
    let mut b = Vec::with_capacity(data.len() * 12);
    for p in data {
        for c in p {
            b.extend_from_slice(&c.to_le_bytes());
        }
    }
    b
}

#[allow(clippy::too_many_arguments)]
fn write_glb_skinned(
    output: &Path,
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    joints: &[u16],
    prims: &[PrimitiveData],
    parts: &[appearance::Part],
    materials: &[MaterialData],
    textures: &[TextureData],
    skel: &Skel,
    anims: &[Anim],
) -> Result<()> {
    let mut buf: Vec<u8> = Vec::new();
    let mut views: Vec<serde_json::Value> = Vec::new();
    let mut accessors: Vec<serde_json::Value> = Vec::new();
    let mut images: Vec<serde_json::Value> = Vec::new();
    let mut gltf_textures: Vec<serde_json::Value> = Vec::new();
    let mut gltf_materials: Vec<serde_json::Value> = Vec::new();

    // Textures + materials (same as static path).
    for tex in textures {
        let vi = add_view(&mut buf, &mut views, &tex.png_bytes, None);
        images.push(serde_json::json!({ "bufferView": vi, "mimeType": "image/png", "name": tex.name }));
        gltf_textures.push(serde_json::json!({ "source": images.len() - 1 }));
    }
    for mat in materials {
        gltf_materials.push(material_to_gltf(mat));
    }

    // Everything is authored in EQ-native space (Z-up). To present a Y-up glTF we
    // rotate the whole rig by `rq` (Z-up -> Y-up). This rotation is baked into the
    // vertex data, joint local transforms, inverse-bind matrices and animation
    // frames (by conjugation) rather than a shared root node — a shared ancestor
    // would be cancelled out by glTF's skinning math (skin matrices factor out the
    // mesh node's global transform).
    let rq = Quat::from_axis_angle(Vec3::X, -std::f32::consts::FRAC_PI_2);
    let rmat = Mat4::from_quat(rq);
    let rot_p = |p: &[f32; 3]| -> [f32; 3] {
        let v = rq * Vec3::from_array(*p);
        [v.x, v.y, v.z]
    };
    let rot_positions: Vec<[f32; 3]> = positions.iter().map(rot_p).collect();
    let rot_normals: Vec<[f32; 3]> = normals.iter().map(rot_p).collect();

    // ── Translation normalization (EQ-native Z-up, BEFORE the Y-up rotation) ──────
    // Compute the posed bind bbox over the un-rotated, EQ-native `positions`
    // (z = height). Center the two horizontal axes (X, Y) and ground the height
    // axis (feet to z = 0). The resulting `offset` is added to the skeleton root
    // bone's rest translation and to every root-bone animation keyframe, but NOT to
    // the inverse-bind matrices (those stay derived from the ORIGINAL skel.world).
    // Because world (rest + every animated pose) carries +offset while the inverse-
    // bind does not, the world-offset and inverse-bind-offset do NOT cancel, so the
    // skinned result is uniformly translated by `offset` in bind pose and in every
    // clip. eq_height is the height extent (offset preserves extent).
    let (mut xmin, mut xmax) = (f32::MAX, f32::MIN);
    let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
    let (mut zmin, mut zmax) = (f32::MAX, f32::MIN);
    for p in positions {
        xmin = xmin.min(p[0]);
        xmax = xmax.max(p[0]);
        ymin = ymin.min(p[1]);
        ymax = ymax.max(p[1]);
        zmin = zmin.min(p[2]);
        zmax = zmax.max(p[2]);
    }
    let eq_height = (zmax - zmin).max(0.0);
    // Conversion-time translation normalization was reverted: it offset the root bone in
    // rest + every animation keyframe, but a single offset cannot center every clip (each
    // has its own root baseline), which displaced the model during animation. Centering is
    // now done at render time from measured bounds. Keep eq_height (height extent) for the
    // renderer's target-height scaling; apply no skeleton offset.
    let _ = (xmin, xmax, ymin, ymax);
    let offset = Vec3::ZERO;

    // Vertex attributes (shared across primitives).
    let (pmin, pmax) = compute_bounds_f32x3(&rot_positions);
    let pos_view = add_view(&mut buf, &mut views, &f32x3_bytes(&rot_positions), Some(34962));
    let pos_acc = add_accessor(
        &mut accessors, pos_view, 5126, rot_positions.len(), "VEC3",
        Some((serde_json::json!(pmin), serde_json::json!(pmax))),
    );
    let nrm_view = add_view(&mut buf, &mut views, &f32x3_bytes(&rot_normals), Some(34962));
    let nrm_acc = add_accessor(&mut accessors, nrm_view, 5126, rot_normals.len(), "VEC3", None);
    let mut uv_bytes = Vec::with_capacity(uvs.len() * 8);
    for u in uvs {
        uv_bytes.extend_from_slice(&u[0].to_le_bytes());
        uv_bytes.extend_from_slice(&u[1].to_le_bytes());
    }
    let uv_view = add_view(&mut buf, &mut views, &uv_bytes, Some(34962));
    let uv_acc = add_accessor(&mut accessors, uv_view, 5126, uvs.len(), "VEC2", None);
    // JOINTS_0 (u16 vec4) and WEIGHTS_0 (f32 vec4).
    let mut j_bytes = Vec::with_capacity(joints.len() * 8);
    let mut w_bytes = Vec::with_capacity(joints.len() * 16);
    for &j in joints {
        for c in [j, 0u16, 0, 0] {
            j_bytes.extend_from_slice(&c.to_le_bytes());
        }
        for c in [1.0f32, 0.0, 0.0, 0.0] {
            w_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
    let j_view = add_view(&mut buf, &mut views, &j_bytes, Some(34962));
    let j_acc = add_accessor(&mut accessors, j_view, 5123, joints.len(), "VEC4", None);
    let w_view = add_view(&mut buf, &mut views, &w_bytes, Some(34962));
    let w_acc = add_accessor(&mut accessors, w_view, 5126, joints.len(), "VEC4", None);

    // Primitives (per material), each with its own index accessor.
    // Use u32 indices (componentType 5125) when the mesh has >65535 vertices;
    // u16 (5123) silently wraps for large meshes and corrupts geometry.
    let use_u32_indices = positions.len() > 65535;
    let mut gltf_prims = Vec::new();
    for prim in prims {
        let mut ib = Vec::with_capacity(prim.indices.len() * if use_u32_indices { 4 } else { 2 });
        if use_u32_indices {
            for &i in &prim.indices {
                ib.extend_from_slice(&i.to_le_bytes());
            }
        } else {
            for &i in &prim.indices {
                ib.extend_from_slice(&(i as u16).to_le_bytes());
            }
        }
        let iv = add_view(&mut buf, &mut views, &ib, Some(34963));
        let idx_component_type = if use_u32_indices { 5125u32 } else { 5123u32 };
        let ia = add_accessor(&mut accessors, iv, idx_component_type, prim.indices.len(), "SCALAR", None);
        let mut prim_json = serde_json::json!({
            "attributes": {
                "POSITION": pos_acc, "NORMAL": nrm_acc, "TEXCOORD_0": uv_acc,
                "JOINTS_0": j_acc, "WEIGHTS_0": w_acc,
            },
            "indices": ia,
            "material": prim.material_idx,
        });
        if let Some(extras) = &prim.extras {
            prim_json["extras"] = extras.clone();
        }
        gltf_prims.push(prim_json);
    }

    // appearance choices, each with a vertex buffer of its own
    let mut part_prims = Vec::new();
    for part in parts {
        let positions: Vec<[f32; 3]> = part.positions.iter().map(rot_p).collect();
        let normals: Vec<[f32; 3]> = part.normals.iter().map(rot_p).collect();
        let (pmin, pmax) = compute_bounds_f32x3(&positions);
        let view = add_view(&mut buf, &mut views, &f32x3_bytes(&positions), Some(34962));
        let position = add_accessor(
            &mut accessors, view, 5126, positions.len(), "VEC3",
            Some((serde_json::json!(pmin), serde_json::json!(pmax))),
        );
        let view = add_view(&mut buf, &mut views, &f32x3_bytes(&normals), Some(34962));
        let normal = add_accessor(&mut accessors, view, 5126, normals.len(), "VEC3", None);
        let uv: Vec<u8> = part.uvs.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
        let view = add_view(&mut buf, &mut views, &uv, Some(34962));
        let texcoord = add_accessor(&mut accessors, view, 5126, part.uvs.len(), "VEC2", None);
        let joint_bytes: Vec<u8> = part.joints.iter()
            .flat_map(|&j| [j, 0, 0, 0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let view = add_view(&mut buf, &mut views, &joint_bytes, Some(34962));
        let joint = add_accessor(&mut accessors, view, 5123, part.joints.len(), "VEC4", None);
        let weight_bytes: Vec<u8> = part.joints.iter()
            .flat_map(|_| [1.0f32, 0.0, 0.0, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        let view = add_view(&mut buf, &mut views, &weight_bytes, Some(34962));
        let weight = add_accessor(&mut accessors, view, 5126, part.joints.len(), "VEC4", None);
        let index_bytes: Vec<u8> = part.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let view = add_view(&mut buf, &mut views, &index_bytes, Some(34963));
        let index = add_accessor(&mut accessors, view, 5125, part.indices.len(), "SCALAR", None);
        part_prims.push(serde_json::json!({
            "attributes": {
                "POSITION": position, "NORMAL": normal, "TEXCOORD_0": texcoord,
                "JOINTS_0": joint, "WEIGHTS_0": weight,
            },
            "indices": index,
            "material": part.material_idx,
            "extras": part.extras,
        }));
    }

    // Inverse bind matrices in the rotated (Y-up) space, column-major.
    // world' = rmat * world_EQ * rmat^-1; invBind = (world')^-1.
    let n = skel.world.len();
    let rmat_inv = rmat.inverse();
    let mut ibm = Vec::with_capacity(n * 64);
    for w in &skel.world {
        let world_yup = rmat * *w * rmat_inv;
        for c in world_yup.inverse().to_cols_array() {
            ibm.extend_from_slice(&c.to_le_bytes());
        }
    }
    let ibm_view = add_view(&mut buf, &mut views, &ibm, None);
    let ibm_acc = add_accessor(&mut accessors, ibm_view, 5126, n, "MAT4", None);

    // ── Nodes ────────────────────────────────────────────────────────────────
    // Joint nodes 0..n-1, with each local transform conjugated by the Y-up
    // rotation: local' = rmat * local * rmat^-1, i.e. t' = rq*t, r' = rq*r*rq^-1.
    // Then the skinned mesh node (a sibling of the joint root, NOT an ancestor).
    let rq_conj = rq.conjugate();
    let mut nodes: Vec<serde_json::Value> = Vec::with_capacity(n + 1);
    for i in 0..n {
        // Root bone (index 0) carries the normalization offset (EQ-native), applied
        // before the Y-up rotation. Children are relative to the root and inherit it.
        let local_t = if i == 0 { skel.local_t[i] + offset } else { skel.local_t[i] };
        let t = rq * local_t;
        let r = (rq * skel.local_r[i] * rq_conj).normalize();
        // Carry the WLD bone name (base track minus the "_TRACK" suffix, e.g.
        // "HUFR_POINT") so the client can locate attachment bones (R_POINT /
        // L_POINT / SHIELD_POINT) for held items by name.
        let bone_name = skel.base_track[i].trim_end_matches("_TRACK");
        let bone_name = if bone_name.is_empty() { format!("BONE{i}") } else { bone_name.to_string() };
        let mut node = serde_json::json!({
            "name": bone_name,
            "translation": [t.x, t.y, t.z],
            "rotation": [r.x, r.y, r.z, r.w],
        });
        if !skel.children[i].is_empty() {
            node["children"] = serde_json::json!(skel.children[i]);
        }
        nodes.push(node);
    }
    // Record the model's true height (EQ-native height extent) on the skeleton root
    // node so the renderer can scale/ground consistently. node 0 is the root joint.
    nodes[0]["extras"] = serde_json::json!({ "eq_height": eq_height });
    let mesh_idx = n;
    nodes.push(serde_json::json!({ "name": "mesh", "mesh": 0, "skin": 0 }));
    let appearance_idx = (!part_prims.is_empty()).then(|| {
        nodes.push(serde_json::json!({
            "name": appearance::MESH_NAME,
            "mesh": 1,
            "skin": 0,
            "scale": [appearance::NODE_SCALE, appearance::NODE_SCALE, appearance::NODE_SCALE],
        }));
        nodes.len() - 1
    });

    let mut gltf_meshes = vec![serde_json::json!({ "name": "combined", "primitives": gltf_prims })];
    let mut scene_nodes = vec![0, mesh_idx];
    if let Some(index) = appearance_idx {
        gltf_meshes.push(serde_json::json!({ "name": appearance::MESH_NAME, "primitives": part_prims }));
        scene_nodes.push(index);
    }

    let skin = serde_json::json!({
        "joints": (0..n).collect::<Vec<_>>(),
        "inverseBindMatrices": ibm_acc,
        "skeleton": 0,
    });

    // ── Animations ─────────────────────────────────────────────────────────────
    let mut gltf_anims = Vec::new();
    for anim in anims {
        let mut channels = Vec::new();
        let mut samplers = Vec::new();
        let dt = anim.frame_ms as f32 / 1000.0;
        for (bone, frames_opt) in anim.bones.iter().enumerate() {
            let frames = match frames_opt {
                Some(f) if !f.is_empty() => f,
                _ => continue,
            };
            // Shared time input for this bone's channels.
            let times: Vec<f32> = (0..frames.len()).map(|f| f as f32 * dt).collect();
            let mut tb = Vec::with_capacity(times.len() * 4);
            for t in &times {
                tb.extend_from_slice(&t.to_le_bytes());
            }
            let t_view = add_view(&mut buf, &mut views, &tb, None);
            let tmax = times.last().copied().unwrap_or(0.0);
            let t_acc = add_accessor(
                &mut accessors, t_view, 5126, times.len(), "SCALAR",
                Some((serde_json::json!([0.0f32]), serde_json::json!([tmax]))),
            );
            // Translation output (rotated into Y-up space). The root bone (index 0)
            // carries the normalization offset in EQ-native space, applied before
            // the Y-up rotation — matching the root rest translation above. Clips
            // with no root translation channel keep the offset rest value instead.
            let mut trb = Vec::with_capacity(frames.len() * 12);
            for (t, _) in frames {
                let tt = rq * (if bone == 0 { *t + offset } else { *t });
                for c in [tt.x, tt.y, tt.z] {
                    trb.extend_from_slice(&c.to_le_bytes());
                }
            }
            let tr_view = add_view(&mut buf, &mut views, &trb, None);
            let tr_acc = add_accessor(&mut accessors, tr_view, 5126, frames.len(), "VEC3", None);
            // Rotation output (conjugated into Y-up space: r' = rq*r*rq^-1).
            let mut rb = Vec::with_capacity(frames.len() * 16);
            for (_, r) in frames {
                let rr = (rq * *r * rq_conj).normalize();
                for c in [rr.x, rr.y, rr.z, rr.w] {
                    rb.extend_from_slice(&c.to_le_bytes());
                }
            }
            let r_view = add_view(&mut buf, &mut views, &rb, None);
            let r_acc = add_accessor(&mut accessors, r_view, 5126, frames.len(), "VEC4", None);

            let s0 = samplers.len();
            samplers.push(serde_json::json!({ "input": t_acc, "output": tr_acc, "interpolation": "LINEAR" }));
            samplers.push(serde_json::json!({ "input": t_acc, "output": r_acc, "interpolation": "LINEAR" }));
            channels.push(serde_json::json!({ "sampler": s0, "target": { "node": bone, "path": "translation" } }));
            channels.push(serde_json::json!({ "sampler": s0 + 1, "target": { "node": bone, "path": "rotation" } }));
        }
        if !channels.is_empty() {
            // Name = "<code>_<semantic>" (e.g. "L01A_walk", "P01A_idle_neutral")
            // so the renderer's substring clip lookup resolves idle/walk/run.
            let name = match anim_label(&anim.code[..3]) {
                Some(label) => format!("{}_{}", anim.code, label),
                None => anim.code.clone(),
            };
            gltf_anims.push(serde_json::json!({ "name": name, "channels": channels, "samplers": samplers }));
        }
    }

    align4(&mut buf);
    let mut gltf = serde_json::json!({
        "asset": { "version": "2.0", "generator": "s3d_to_gltf (skinned)" },
        "scene": 0,
        "scenes": [{ "nodes": scene_nodes }],
        "nodes": nodes,
        "meshes": gltf_meshes,
        "skins": [skin],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{ "byteLength": buf.len() }],
        "materials": gltf_materials,
        "images": images,
        "textures": gltf_textures,
    });
    if !gltf_anims.is_empty() {
        gltf["animations"] = serde_json::json!(gltf_anims);
    }

    let json_str = serde_json::to_string(&gltf)?;
    let json_bytes = json_str.as_bytes();
    let json_padded = (json_bytes.len() + 3) & !3;
    let total = 12 + 8 + json_padded + 8 + buf.len();

    let mut out = fs::File::create(output)
        .with_context(|| format!("failed to create {}", output.display()))?;
    out.write_all(&0x46546C67u32.to_le_bytes())?;
    out.write_all(&2u32.to_le_bytes())?;
    out.write_all(&(total as u32).to_le_bytes())?;
    out.write_all(&(json_padded as u32).to_le_bytes())?;
    out.write_all(&0x4E4F534Au32.to_le_bytes())?;
    out.write_all(json_bytes)?;
    for _ in json_bytes.len()..json_padded {
        out.write_all(b" ")?;
    }
    out.write_all(&(buf.len() as u32).to_le_bytes())?;
    out.write_all(&0x004E4942u32.to_le_bytes())?;
    out.write_all(&buf)?;
    eprintln!("  wrote {} bytes to {}", total, output.display());
    Ok(())
}

/// List every model (HierarchicalSpriteDef = skeleton) in an archive, its 3-char
/// code, dag count, and whether its body mesh is new-format (skin_assignment_groups)
/// or old-format (rigid per-bone meshes referenced by dags).
fn list_models(input: &Path) -> Result<()> {
    let file = fs::File::open(input)?;
    let mut pfs = libeq_pfs::PfsReader::open(file)?;
    let filenames = pfs.filenames()?;
    for wld_name in filenames.iter().filter(|f| f.to_lowercase().ends_with(".wld")) {
        let bytes = match pfs.get(wld_name) {
            Ok(Some(b)) => b,
            _ => continue,
        };
        let doc = match WldDoc::parse(&bytes) {
            Ok(d) => d,
            Err(_) => continue,
        };
        // Index DmSpriteDef2 by name for quick prefix lookup.
        let meshes: Vec<(&str, &DmSpriteDef2)> = doc
            .fragment_iter::<DmSpriteDef2>()
            .map(|m| (doc.get_string(m.name_reference).unwrap_or(""), m))
            .collect();
        let skels: Vec<_> = doc.fragment_iter::<HierarchicalSpriteDef>().collect();
        println!("=== {} : {} skeletons, {} meshes ===", wld_name, skels.len(), meshes.len());
        for skel in &skels {
            let name = doc.get_string(skel.name_reference).unwrap_or("?");
            let code = name.split('_').next().unwrap_or(name);
            // Find body mesh for this code.
            let body = meshes.iter().find(|(mn, _)| {
                mn.starts_with(code) && !mn.contains("HE") && mn.ends_with("_DMSPRITEDEF")
            });
            let (mesh_kind, verts) = match body {
                Some((_, m)) if !m.skin_assignment_groups.is_empty() =>
                    ("skinned", m.positions.len()),
                Some((_, m)) => ("rigid/old", m.positions.len()),
                None => ("no-body-mesh", 0),
            };
            // Count rigidly-attached meshes (dag.mesh_or_sprite_reference != 0).
            let attached = skel.dags.iter().filter(|d| d.mesh_or_sprite_reference != 0).count();
            println!(
                "  {:<14} code={:<4} dags={:<3} {:<14} body_verts={} dag_meshes={}",
                name, code, skel.dags.len(), mesh_kind, verts, attached
            );
        }
    }
    Ok(())
}

/// Inspect the skeleton and animation track naming inside a character archive.
pub fn analyze_anims(input: &Path) -> Result<()> {
    use std::collections::BTreeMap;
    let file = fs::File::open(input)?;
    let mut pfs = libeq_pfs::PfsReader::open(file)?;
    let filenames = pfs.filenames()?;
    for wld_name in filenames.iter().filter(|f| f.to_lowercase().ends_with(".wld")) {
        let bytes = match pfs.get(wld_name) {
            Ok(Some(b)) => b,
            _ => continue,
        };
        let doc = match WldDoc::parse(&bytes) {
            Ok(d) => d,
            Err(_) => continue,
        };
        println!("=== {} ===", wld_name);
        // Skeleton + base track names per dag.
        if let Some(skel) = doc.fragment_iter::<HierarchicalSpriteDef>().next() {
            println!("HierarchicalSpriteDef: {} dags", skel.dags.len());
            let mut base_names = Vec::new();
            for (i, dag) in skel.dags.iter().enumerate() {
                let track = if dag.track_reference > 0 {
                    doc.at((dag.track_reference - 1) as usize)
                        .and_then(|f| f.as_any().downcast_ref::<Track>())
                } else {
                    None
                };
                let tname = track
                    .and_then(|t| doc.get_string(t.name_reference))
                    .unwrap_or("?");
                if i < 6 {
                    println!("  dag[{}] base_track='{}'", i, tname);
                }
                base_names.push(tname.to_string());
            }
            // Dump every code-stripped bone suffix (skip leading 3-char model code)
            // for donor-skeleton comparison.
            if std::env::var("DUMP_BONES").is_ok() {
                for b in &base_names {
                    let suffix = if b.len() > 3 { &b[3..] } else { b.as_str() };
                    println!("BONE {}", suffix);
                }
            }
        }
        // Group ALL track names by leading 3-char animation code (Cxx/Lxx/etc.).
        let mut by_prefix: BTreeMap<String, usize> = BTreeMap::new();
        let mut total = 0;
        for t in doc.fragment_iter::<Track>() {
            let name = doc.get_string(t.name_reference).unwrap_or("");
            total += 1;
            let prefix = name.chars().take(3).collect::<String>();
            *by_prefix.entry(prefix).or_insert(0) += 1;
        }
        println!("Total Track(0x13) fragments: {}", total);
        println!("Track-name prefixes (3-char) -> count:");
        for (p, c) in &by_prefix {
            println!("  '{}' x{}", p, c);
        }
        // Sample some full track names.
        println!("Sample track names:");
        for t in doc.fragment_iter::<Track>().take(10) {
            println!("  {}", doc.get_string(t.name_reference).unwrap_or("?"));
        }
        // All track names matching an optional filter substring.
        if let Ok(filter) = std::env::var("TRACK_FILTER") {
            println!("Tracks containing '{}':", filter);
            for t in doc.fragment_iter::<Track>() {
                let nm = doc.get_string(t.name_reference).unwrap_or("?");
                if nm.contains(&filter) {
                    println!("  {}", nm);
                }
            }
        }
    }
    Ok(())
}

/// Write `meshes` to a GLB with one implicit identity node per mesh (node `i`
/// references mesh `i`, no transform). A thin wrapper over [`write_glb_instanced`]
/// — the shared writer does all buffer/accessor/mesh work; this only supplies the
/// default node list. Used by the single-model bakes (character and EQG archives).
pub(crate) fn write_glb(
    output: &Path,
    meshes: &[MeshData],
    materials: &[MaterialData],
    textures: &[TextureData],
) -> Result<()> {
    let nodes: Vec<NodeDef> = (0..meshes.len())
        .map(|mesh_idx| NodeDef { mesh_idx, matrix: None })
        .collect();
    write_glb_instanced(output, meshes, materials, textures, &nodes)
}

/// Write `meshes`, `materials`, and `textures` to a binary glTF (GLB) file, with
/// `nodes[]` built from the supplied [`NodeDef`] list — each node references a
/// mesh by index and carries an optional column-major 4x4 `matrix` (identity when
/// `None`). Decoupling nodes from meshes lets a single welded mesh be instanced by
/// many placement nodes, which is how zone baking shares one mesh per object model.
pub(crate) fn write_glb_instanced(
    output: &Path,
    meshes: &[MeshData],
    materials: &[MaterialData],
    textures: &[TextureData],
    nodes_in: &[NodeDef],
) -> Result<()> {
    write_glb_instanced_with_vertex_alpha(
        output, meshes, materials, textures, nodes_in, &std::collections::BTreeMap::new(),
    )
}

/// Write optional per-primitive alpha as normalized white RGBA vertex colors.
/// Keys are (mesh index, primitive index); each array covers the mesh's full
/// vertex pool. Unspecified primitives remain uncolored. Validate all bindings
/// before creating the output so invalid bindings cannot replace an existing file.
pub(crate) fn write_glb_instanced_with_vertex_alpha(
    output: &Path,
    meshes: &[MeshData],
    materials: &[MaterialData],
    textures: &[TextureData],
    nodes_in: &[NodeDef],
    vertex_alpha: &std::collections::BTreeMap<(usize, usize), Vec<u8>>,
) -> Result<()> {
    write_glb_instanced_metadata(output, meshes, materials, textures, nodes_in, vertex_alpha, None)
}

/// Supported standard extensions for prepared GLB artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum GlbExtension {
    MaterialsUnlit,
}
impl GlbExtension {
    fn name(self) -> &'static str {
        match self {
            Self::MaterialsUnlit => "KHR_materials_unlit",
        }
    }
}

/// Optional document extras, node names and typed extension declarations.
#[derive(Default)]
pub(crate) struct GlbMetadata {
    pub extras: Option<serde_json::Value>,
    pub node_names: std::collections::BTreeMap<usize, String>,
    pub extensions_used: std::collections::BTreeSet<GlbExtension>,
    pub extensions_required: std::collections::BTreeSet<GlbExtension>,
}

pub(crate) fn write_glb_instanced_metadata(
    output: &Path,
    meshes: &[MeshData],
    materials: &[MaterialData],
    textures: &[TextureData],
    nodes_in: &[NodeDef],
    vertex_alpha: &std::collections::BTreeMap<(usize, usize), Vec<u8>>,
    metadata: Option<&GlbMetadata>,
) -> Result<()> {
    let prepared_materials: Vec<_> = materials.iter().map(material_to_gltf).collect();
    let colors = vertex_alpha.iter()
        .map(|(&key, alpha)| (key, PrimitiveColors::Alpha(alpha)))
        .collect();
    write_glb_instanced_prepared(
        output, meshes, &prepared_materials, textures, nodes_in, &colors, metadata, "s3d_to_gltf",
    )
}

/// Internal colors keep the legacy normalized-byte encoding separate from full RGBA.
pub(crate) enum PrimitiveColors<'a> {
    Alpha(&'a [u8]),
    Rgba(&'a [[f32; 4]]),
}
impl PrimitiveColors<'_> {
    fn len(&self) -> usize {
        match self {
            Self::Alpha(a) => a.len(),
            Self::Rgba(a) => a.len(),
        }
    }
}

pub(crate) fn write_glb_instanced_prepared(
    output: &Path,
    meshes: &[MeshData],
    materials: &[serde_json::Value],
    textures: &[TextureData],
    nodes_in: &[NodeDef],
    colors: &std::collections::BTreeMap<(usize, usize), PrimitiveColors<'_>>,
    metadata: Option<&GlbMetadata>,
    generator: &str,
) -> Result<()> {
    if let Some(metadata) = metadata {
        anyhow::ensure!(metadata.node_names.keys().all(|&i| i < nodes_in.len()), "node name references missing node");
    }
    for (&(mesh_idx, prim_idx), color) in colors {
        let mesh = meshes.get(mesh_idx)
            .with_context(|| format!("vertex color references missing mesh {mesh_idx}"))?;
        anyhow::ensure!(prim_idx < mesh.primitives.len(), "vertex color references missing primitive {prim_idx} in mesh {mesh_idx}");
        anyhow::ensure!(color.len() == mesh.positions.len(), "vertex color count {} differs from vertex count {} in mesh {mesh_idx} primitive {prim_idx}", color.len(), mesh.positions.len());
    }
    let mut buffer_data: Vec<u8> = Vec::new();
    let mut buffer_views: Vec<serde_json::Value> = Vec::new();
    let mut accessors: Vec<serde_json::Value> = Vec::new();
    let mut images: Vec<serde_json::Value> = Vec::new();
    let mut gltf_textures: Vec<serde_json::Value> = Vec::new();
    let mut gltf_materials: Vec<serde_json::Value> = Vec::new();
    let mut gltf_meshes: Vec<serde_json::Value> = Vec::new();

    // Textures -> embedded PNG images, preserving caller-supplied names.
    for tex in textures {
        let view_idx = buffer_views.len();
        let byte_offset = buffer_data.len() as u32;
        buffer_data.extend_from_slice(&tex.png_bytes);
        while buffer_data.len() % 4 != 0 {
            buffer_data.push(0);
        }
        buffer_views.push(serde_json::json!({
            "buffer": 0,
            "byteOffset": byte_offset,
            "byteLength": tex.png_bytes.len(),
        }));
        images.push(serde_json::json!({
            "bufferView": view_idx,
            "mimeType": "image/png",
            "name": tex.name,
        }));
        gltf_textures.push(serde_json::json!({ "source": images.len() - 1 }));
    }

    // Materials.
    for mat in materials {
        gltf_materials.push(mat.clone());
    }

    // Meshes (no implicit per-mesh node here — nodes come from `nodes_in`).
    for (mesh_idx, mesh) in meshes.iter().enumerate() {
        let mut attributes = serde_json::Map::new();

        let pos_offset = buffer_data.len() as u32;
        for p in &mesh.positions {
            buffer_data.extend_from_slice(&p[0].to_le_bytes());
            buffer_data.extend_from_slice(&p[1].to_le_bytes());
            buffer_data.extend_from_slice(&p[2].to_le_bytes());
        }
        let pos_byte_len = (mesh.positions.len() * 12) as u32;
        let pos_view_idx = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": pos_offset, "byteLength": pos_byte_len, "target": 34962,
        }));
        let (pos_min, pos_max) = compute_bounds_f32x3(&mesh.positions);
        let pos_acc_idx = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": pos_view_idx, "componentType": 5126,
            "count": mesh.positions.len(), "type": "VEC3", "min": pos_min, "max": pos_max,
        }));
        attributes.insert("POSITION".to_string(), serde_json::json!(pos_acc_idx));

        let norm_offset = buffer_data.len() as u32;
        for n in &mesh.normals {
            buffer_data.extend_from_slice(&n[0].to_le_bytes());
            buffer_data.extend_from_slice(&n[1].to_le_bytes());
            buffer_data.extend_from_slice(&n[2].to_le_bytes());
        }
        let norm_byte_len = (mesh.normals.len() * 12) as u32;
        let norm_view_idx = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": norm_offset, "byteLength": norm_byte_len, "target": 34962,
        }));
        let norm_acc_idx = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": norm_view_idx, "componentType": 5126,
            "count": mesh.normals.len(), "type": "VEC3",
        }));
        attributes.insert("NORMAL".to_string(), serde_json::json!(norm_acc_idx));

        let uv_offset = buffer_data.len() as u32;
        for u in &mesh.uvs {
            buffer_data.extend_from_slice(&u[0].to_le_bytes());
            buffer_data.extend_from_slice(&u[1].to_le_bytes());
        }
        let uv_byte_len = (mesh.uvs.len() * 8) as u32;
        let uv_view_idx = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": uv_offset, "byteLength": uv_byte_len, "target": 34962,
        }));
        let uv_acc_idx = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": uv_view_idx, "componentType": 5126,
            "count": mesh.uvs.len(), "type": "VEC2",
        }));
        attributes.insert("TEXCOORD_0".to_string(), serde_json::json!(uv_acc_idx));

        // Use u32 indices (componentType 5125) when the mesh has >65535 vertices;
        // u16 (5123) silently wraps for large merged terrain meshes and corrupts geometry.
        let use_u32_indices = mesh.positions.len() > 65535;
        let mut gltf_primitives = Vec::new();
        for (prim_idx, prim) in mesh.primitives.iter().enumerate() {
            let idx_offset = buffer_data.len() as u32;
            if use_u32_indices {
                for &i in &prim.indices {
                    buffer_data.extend_from_slice(&i.to_le_bytes());
                }
            } else {
                for &i in &prim.indices {
                    buffer_data.extend_from_slice(&(i as u16).to_le_bytes());
                }
            }
            while buffer_data.len() % 4 != 0 {
                buffer_data.push(0);
            }
            let idx_byte_len = prim.indices.len() * if use_u32_indices { 4 } else { 2 };
            let idx_component_type = if use_u32_indices { 5125u32 } else { 5123u32 };
            let idx_view_idx = buffer_views.len();
            buffer_views.push(serde_json::json!({
                "buffer": 0, "byteOffset": idx_offset,
                "byteLength": idx_byte_len, "target": 34963,
            }));
            let idx_acc_idx = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": idx_view_idx, "componentType": idx_component_type,
                "count": prim.indices.len(), "type": "SCALAR",
            }));
            let mut prim_json = serde_json::json!({
                "attributes": attributes,
                "indices": idx_acc_idx,
                "material": prim.material_idx,
            });
            if let Some(color) = colors.get(&(mesh_idx, prim_idx)) {
                let color_offset = buffer_data.len();
                let (component_type, byte_len, normalized) = match color {
                    PrimitiveColors::Alpha(alpha) => {
                        for &a in *alpha {
                            buffer_data.extend_from_slice(&[255, 255, 255, a]);
                        }
                        (5121, alpha.len() * 4, true)
                    }
                    PrimitiveColors::Rgba(rgba) => {
                        for pixel in *rgba {
                            for channel in pixel {
                                buffer_data.extend_from_slice(&channel.to_le_bytes());
                            }
                        }
                        (5126, rgba.len() * 16, false)
                    }
                };
                let color_view_idx = buffer_views.len();
                buffer_views.push(serde_json::json!({
                    "buffer": 0, "byteOffset": color_offset,
                    "byteLength": byte_len, "target": 34962,
                }));
                let color_acc_idx = accessors.len();
                let mut accessor = serde_json::json!({
                    "bufferView": color_view_idx, "componentType": component_type,
                    "count": color.len(), "type": "VEC4",
                });
                if normalized {
                    accessor["normalized"] = serde_json::json!(true);
                }
                accessors.push(accessor);
                prim_json["attributes"]["COLOR_0"] = serde_json::json!(color_acc_idx);
            }
            if let Some(extras) = &prim.extras {
                prim_json["extras"] = extras.clone();
            }
            gltf_primitives.push(prim_json);
        }

        gltf_meshes.push(serde_json::json!({
            "name": mesh.name,
            "primitives": gltf_primitives,
        }));
    }

    // Nodes: one per NodeDef, referencing a mesh + optional column-major matrix.
    let mut nodes: Vec<serde_json::Value> = Vec::with_capacity(nodes_in.len());
    for (node_index, nd) in nodes_in.iter().enumerate() {
        let mut node = serde_json::Map::new();
        node.insert("mesh".to_string(), serde_json::json!(nd.mesh_idx));
        if let Some(name) = metadata.and_then(|m| m.node_names.get(&node_index)) {
            node.insert("name".to_string(), serde_json::json!(name));
        }
        if let Some(m) = nd.matrix {
            // glTF `matrix` is a flat 16-element column-major array.
            let flat: Vec<f32> = m.iter().flat_map(|col| col.iter().copied()).collect();
            node.insert("matrix".to_string(), serde_json::json!(flat));
        }
        nodes.push(serde_json::Value::Object(node));
    }

    while buffer_data.len() % 4 != 0 {
        buffer_data.push(0);
    }

    let mut gltf = serde_json::json!({
        "asset": { "version": "2.0", "generator": generator },
        "scene": 0,
        "scenes": [{ "name": "scene", "nodes": (0..nodes.len()).collect::<Vec<_>>() }],
        "nodes": nodes,
        "meshes": gltf_meshes,
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{ "byteLength": buffer_data.len() }],
        "materials": gltf_materials,
        "images": images,
        "textures": gltf_textures,
    });

    // glTF optional collections require at least one entry when present.
    for key in ["images", "textures"] {
        if gltf.get(key).and_then(serde_json::Value::as_array).is_some_and(Vec::is_empty) {
            gltf.as_object_mut().expect("GLB root is an object").remove(key);
        }
    }

    if let Some(extras) = metadata.and_then(|m| m.extras.as_ref()) {
        gltf["extras"] = extras.clone();
    }

    if let Some(metadata) = metadata {
        anyhow::ensure!(
            metadata
                .extensions_required
                .is_subset(&metadata.extensions_used),
            "required GLB extensions must also be declared used"
        );
        for (key, extensions) in [
            ("extensionsUsed", &metadata.extensions_used),
            ("extensionsRequired", &metadata.extensions_required),
        ] {
            if !extensions.is_empty() {
                gltf[key] =
                    serde_json::json!(extensions.iter().map(|e| e.name()).collect::<Vec<_>>());
            }
        }
    }

    let json_bytes = serde_json::to_vec(&gltf)?;
    let total = glb_layout(&json_bytes, &buffer_data, u32::MAX as usize)?.2;
    let mut out = fs::File::create(output)
        .with_context(|| format!("failed to create {}", output.display()))?;
    write_glb_document(&mut out, &json_bytes, &buffer_data, u32::MAX as usize)?;
    eprintln!("  wrote {} bytes to {}", total, output.display());
    Ok(())
}

fn glb_layout(json: &[u8], bin: &[u8], limit: usize) -> Result<(usize, usize, usize)> {
    let json_len = json
        .len()
        .checked_add(3)
        .context("GLB JSON size overflow")?
        & !3;
    let bin_len = bin.len().checked_add(3).context("GLB BIN size overflow")? & !3;
    let total = json_len
        .checked_add(bin_len)
        .and_then(|n| n.checked_add(28))
        .context("GLB size overflow")?;
    anyhow::ensure!(
        total <= limit && total <= u32::MAX as usize,
        "GLB output byte limit exceeded"
    );
    Ok((json_len, bin_len, total))
}

/// Shared streaming packaging boundary; validate the complete layout before writing.
pub(crate) fn write_glb_document(
    mut out: impl Write,
    json: &[u8],
    bin: &[u8],
    limit: usize,
) -> Result<()> {
    let (json_len, bin_len, total) = glb_layout(json, bin, limit)?;
    for word in [0x46546C67u32, 2, total as u32, json_len as u32, 0x4E4F534A] {
        out.write_all(&word.to_le_bytes())?;
    }
    out.write_all(json)?;
    out.write_all(&[b' '; 3][..json_len - json.len()])?;
    out.write_all(&(bin_len as u32).to_le_bytes())?;
    out.write_all(&0x004E4942u32.to_le_bytes())?;
    out.write_all(bin)?;
    out.write_all(&[0; 3][..bin_len - bin.len()])?;
    Ok(())
}

/// Bounded in-memory wrapper for callers constructing a validated candidate.
pub(crate) fn encode_glb_document(json: &[u8], bin: &[u8], limit: usize) -> Result<Vec<u8>> {
    let total = glb_layout(json, bin, limit)?.2;
    let mut out = Vec::new();
    out.try_reserve_exact(total).context("reserve GLB output")?;
    write_glb_document(&mut out, json, bin, limit)?;
    Ok(out)
}

#[cfg(test)]
mod document_packaging_tests {
    #[test]
    fn bounded_streaming_packaging_matches_vec_and_refuses_before_writing() {
        let mut sink = b"existing".to_vec();
        assert!(super::write_glb_document(&mut sink, b"{}", b"bin", 1).is_err());
        assert_eq!(sink, b"existing");
        let mut sink = Vec::new();
        super::write_glb_document(&mut sink, b"{}", b"bin", 36).unwrap();
        let expected = [
            b"glTF".as_slice(),
            &2u32.to_le_bytes(),
            &36u32.to_le_bytes(),
            &4u32.to_le_bytes(),
            b"JSON",
            b"{}  ",
            &4u32.to_le_bytes(),
            b"BIN\0",
            b"bin\0",
        ]
        .concat();
        assert_eq!(sink, expected);
        assert_eq!(sink, super::encode_glb_document(b"{}", b"bin", 36).unwrap());
    }
}

fn compute_bounds_f32x3(positions: &[[f32; 3]]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for p in positions {
        for i in 0..3 {
            if p[i] < min[i] { min[i] = p[i]; }
            if p[i] > max[i] { max[i] = p[i]; }
        }
    }
    (min, max)
}

/// Bake held-weapon models from the gequip archives into a single `weapons.glb`.
/// Iterates every archive in `archives` (relative to `raw_dir`), parses each WLD, and
/// collects every mesh whose name (uppercased) starts with `"IT"` as a model-local
/// [`crate::zone::ZoneMesh`] via [`crate::zone::zone_meshes_from_mesh`]. Each unique
/// uppercased mesh name becomes one identity-node mesh in the output GLB, with
/// textures embedded.  Returns `Ok(false)` without writing anything when no `IT`
/// meshes are found (e.g. all archives missing).
pub(crate) fn bake_weapons_glb(
    raw_dir: &Path,
    archives: &[&str],
    out_glb: &Path,
) -> anyhow::Result<bool> {
    use std::collections::BTreeMap;
    // BTreeMap, not HashMap: `write_object_models_glb` walks this in key order and
    // the GLB must be byte-identical across bakes (issue #50).
    let mut models: BTreeMap<String, Vec<crate::zone::ZoneMesh>> = BTreeMap::new();
    let mut pfs_for_tex: Vec<libeq_pfs::PfsReader<std::fs::File>> = Vec::new();
    for arch in archives {
        let p = raw_dir.join(arch);
        // A gequip archive that simply isn't installed is fine to skip; one that
        // exists but can't be opened or parsed is a broken input, not a skip.
        let file = match std::fs::File::open(&p) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).with_context(|| format!("open {}", p.display())),
        };
        let mut pfs = libeq_pfs::PfsReader::open(file)
            .with_context(|| format!("parse PFS {}", p.display()))?;
        let names = pfs.filenames().with_context(|| format!("list {}", p.display()))?;
        for wn in names.iter().filter(|f| f.to_lowercase().ends_with(".wld")) {
            let bytes = match pfs.get(wn).with_context(|| format!("read {wn} from {}", p.display()))? {
                Some(b) => b,
                None => continue,
            };
            let wld = match libeq_wld::load(&bytes) {
                Ok(w) => w,
                // Tolerant, like `convert_s3d_to_glb`: a weapons archive holds many
                // WLDs and an odd one that won't parse shouldn't sink the rest — but
                // say so rather than dropping it silently.
                Err(e) => {
                    eprintln!("  warning: skipping {wn} in {}: {e}", p.display());
                    continue;
                }
            };
            for mesh in wld.meshes() {
                let Some(name) = mesh.name() else { continue };
                let base = crate::zone::object_base_name(name);
                if !base.starts_with("IT") { continue; }
                let zms = crate::zone::zone_meshes_from_mesh(&mesh);
                if !zms.is_empty() {
                    models.entry(base).or_default().extend(zms);
                }
            }
        }
        // Reopen the archive for the texture-decode pass.
        let f = std::fs::File::open(&p).with_context(|| format!("reopen {}", p.display()))?;
        pfs_for_tex.push(
            libeq_pfs::PfsReader::open(f).with_context(|| format!("reparse PFS {}", p.display()))?,
        );
    }
    if models.is_empty() {
        return Ok(false);
    }
    // zone_meshes_from_mesh emits raw WLD (bottom-origin) UVs; convert to glTF
    // convention per texture container. The gequip archives are mixed-era:
    // gequip/gequip2 are all real BMP (flip V), gequip3-8 are all DDS repacks
    // (keep raw V) — the per-texture sniff handles both.
    crate::zone::apply_gltf_v_convention(models.values_mut().flatten(), &mut pfs_for_tex);
    crate::zone::write_object_models_glb(models, &mut pfs_for_tex, out_glb)
}

// ── EQG boat/ship model → glb (#194) ──────────────────────────────────────────────────────────────
// RoF2 boat NPC models (row.eqg = Rowboat, shi.eqg = Ship, …) are EQG archives (same PFS container
// as S3D) holding an EQGM `.mod` mesh, NOT WLD. Parse the static mesh + its diffuse textures and reuse
// the shared glTF writer. Byte layouts verified against the RoF2 files.

struct EqgMesh {
    positions: Vec<[f32; 3]>,
    normals:   Vec<[f32; 3]>,
    uvs:       Vec<[f32; 2]>,
    /// (v0, v1, v2, material_index) per triangle.
    tris:      Vec<(u32, u32, u32, usize)>,
    /// Diffuse texture filename per material (lowercased), if any.
    mat_textures: Vec<Option<String>>,
}

/// Adapt raw EQGM/EQGT geometry to the static, diffuse-only glTF path.
/// Bone suffixes remain uninterpreted, preserving the existing boat bind pose.
/// Vertex colors and secondary UVs are not used by this converter yet.
fn parse_eqg_model(b: &[u8]) -> Result<EqgMesh> {
    let raw = libeq_eqg::mesh::parse(b).context("parsing EQG static geometry")?;
    let mut mat_textures = Vec::with_capacity(raw.materials.len());
    for (material_index, material) in raw.materials.iter().enumerate() {
        anyhow::ensure!(
            material.shader_offset.is_some(),
            "EQG material {material_index} has unresolved shader word 0xffffffff"
        );
        let mut diffuse = None;
        for property in &material.properties {
            let name = std::str::from_utf8(raw.string(property.name_offset)?)
                .with_context(|| {
                    format!("EQG material {material_index} property name is not UTF-8")
                })?
                .to_lowercase();
            if property.kind == 2 && name.contains("texturediffuse0") {
                let texture =
                    std::str::from_utf8(raw.string(property.value)?).with_context(|| {
                        format!("EQG material {material_index} diffuse texture is not UTF-8")
                    })?;
                diffuse = Some(texture.to_lowercase());
            }
        }
        mat_textures.push(diffuse);
    }

    let mut positions = Vec::with_capacity(raw.vertices.len());
    let mut normals = Vec::with_capacity(raw.vertices.len());
    let mut uvs = Vec::with_capacity(raw.vertices.len());
    for (index, vertex) in raw.vertices.iter().enumerate() {
        for (name, values) in [
            ("position", vertex.position.as_slice()),
            ("normal", vertex.normal.as_slice()),
            ("primary UV", vertex.uv0.as_slice()),
        ] {
            if !values.iter().all(|value| value.is_finite()) {
                anyhow::bail!("EQG vertex {index} has non-finite {name}");
            }
        }
        positions.push(vertex.position);
        normals.push(vertex.normal);
        uvs.push(vertex.uv0);
    }

    let mut tris = Vec::with_capacity(raw.triangles.len());
    for (index, triangle) in raw.triangles.iter().enumerate() {
        let material = usize::try_from(triangle.material_index)
            .context("EQG triangle material index does not fit this platform")?;
        if material >= mat_textures.len() {
            anyhow::bail!(
                "EQG triangle {index} material {} is unsupported by static conversion ({} materials)",
                triangle.material_index,
                mat_textures.len()
            );
        }
        let [v0, v1, v2] = triangle.vertex_indices;
        tris.push((v0, v1, v2, material));
    }
    Ok(EqgMesh {
        positions,
        normals,
        uvs,
        tris,
        mat_textures,
    })
}

/// Group `(v0, v1, v2, material_index)` triangles into one [`PrimitiveData`] per
/// material, ordered by ascending material index with each material's triangle
/// indices kept in encounter order. Uses a `BTreeMap` so the output order depends
/// only on the input, never on the hasher's per-run seed — without this the EQG
/// `.glb` (and the `common` set built from it) got a fresh CAS digest every bake
/// (issue #50).
fn primitives_by_material(tris: &[(u32, u32, u32, usize)]) -> Vec<PrimitiveData> {
    let mut by_mat: std::collections::BTreeMap<usize, Vec<u32>> = std::collections::BTreeMap::new();
    for &(a, b, c, mat) in tris {
        by_mat.entry(mat).or_default().extend_from_slice(&[a, b, c]);
    }
    by_mat
        .into_iter()
        .map(|(material_idx, indices)| PrimitiveData { indices, material_idx, extras: None })
        .collect()
}

/// Convert an EQG boat/ship archive (`row.eqg`, `shi.eqg`, …) to a static `.glb`. Picks the visual
/// mesh — the shortest-named `.mod`/`.ter` that isn't a `col_` collision hull — parses it, rotates
/// EQ Z-up → glTF Y-up (as the S3D path does), and reuses [`write_glb`]. #194.
pub fn eqg_to_glb_model(input_eqg: &Path, output_glb: &Path) -> Result<()> {
    let file = fs::File::open(input_eqg).with_context(|| format!("open {}", input_eqg.display()))?;
    let mut pfs = libeq_pfs::PfsReader::open(file)
        .with_context(|| format!("parse PFS {}", input_eqg.display()))?;
    let filenames = pfs.filenames().context("list PFS filenames")?;
    let mesh_name = filenames.iter()
        .filter(|f| {
            let l = f.to_lowercase();
            (l.ends_with(".mod") || l.ends_with(".ter")) && !l.starts_with("col_")
        })
        .min_by_key(|f| f.len())
        .cloned()
        .with_context(|| format!("no visual .mod/.ter mesh in {}", input_eqg.display()))?;
    let bytes = pfs.get(&mesh_name).context("read mesh")?
        .with_context(|| format!("empty mesh entry {mesh_name}"))?;
    let model = parse_eqg_model(&bytes)
        .with_context(|| format!("parse {mesh_name}"))?;

    // EQ Z-up → glTF Y-up, matching the S3D converter's rotation.
    let rq = Quat::from_axis_angle(Vec3::X, -std::f32::consts::FRAC_PI_2);
    let rot = |p: &[f32; 3]| { let v = rq * Vec3::from_array(*p); [v.x, v.y, v.z] };
    let positions: Vec<[f32; 3]> = model.positions.iter().map(rot).collect();
    let normals: Vec<[f32; 3]> = model.normals.iter().map(rot).collect();

    // Distinct diffuse textures + one material per source material.
    let mut textures: Vec<TextureData> = Vec::new();
    let mut tex_idx: HashMap<String, usize> = HashMap::new();
    let mut materials: Vec<MaterialData> = Vec::with_capacity(model.mat_textures.len());
    for (mi, tex) in model.mat_textures.iter().enumerate() {
        let texture_idx = match tex {
            Some(name) if !name.is_empty() => {
                if let Some(&i) = tex_idx.get(name) {
                    Some(i)
                } else {
                    // A material that names a texture must get that texture: a
                    // read/decode failure or an absent file is a hard error, not
                    // a silently untextured primitive (issue #50).
                    let png = try_load_image(&mut pfs, name, AlphaMode::Opaque)
                        .with_context(|| format!("mat{mi} texture '{name}'"))?
                        .with_context(|| {
                            format!(
                                "mat{mi} references texture '{name}', absent from {}",
                                input_eqg.display()
                            )
                        })?;
                    let i = textures.len();
                    textures.push(TextureData { name: name.clone(), png_bytes: png });
                    tex_idx.insert(name.clone(), i);
                    Some(i)
                }
            }
            _ => None,
        };
        materials.push(MaterialData {
            name: format!("mat{mi}"),
            texture_idx,
            base_color: [1.0, 1.0, 1.0, 1.0],
            alpha_mode: AlphaMode::Opaque,
            anim: None,
        });
    }

    // Group triangles into one primitive per material (deterministic order — #50).
    let primitives = primitives_by_material(&model.tris);

    // The authored collision hull (`col_<mesh>.mod`), when the archive has one, rides along as a
    // second mesh named `__collision__`: positions only, never drawn, the same convention the zone
    // bake uses. The renderer must not draw it and the client collides against it instead of the
    // visual mesh, whose rails and hull are not the solid the native client used.
    // A hull that is missing, unreadable or empty is not a reason to lose the boat: it is baked
    // without collision (a warning says why) and the client falls back to the visual mesh.
    let collision = match collision_mesh_name(&filenames, &mesh_name) {
        Some(name) if materials.is_empty() => {
            eprintln!("  warning: {name} not baked: the visual mesh has no material to reference");
            None
        }
        Some(name) => match read_collision_mesh(&mut pfs, &name, &rot) {
            Ok(mesh) => Some(mesh),
            Err(e) => {
                eprintln!("  warning: {name} not baked: {e:#}");
                None
            }
        },
        None => None,
    };

    let mut meshes = vec![MeshData { name: mesh_name, positions, normals, uvs: model.uvs, primitives }];
    meshes.extend(collision);
    write_glb(output_glb, &meshes, &materials, &textures)
}

/// Reads and rotates the authored collision hull `name` into the `__collision__` mesh.
fn read_collision_mesh(
    pfs: &mut libeq_pfs::PfsReader<std::fs::File>,
    name: &str,
    rot: &dyn Fn(&[f32; 3]) -> [f32; 3],
) -> Result<MeshData> {
    let bytes = pfs.get(name).context("read collision mesh")?
        .with_context(|| format!("empty collision mesh entry {name}"))?;
    let (col_positions, indices) = parse_eqg_collision(&bytes)
        .with_context(|| format!("parse {name}"))?;
    anyhow::ensure!(!indices.is_empty(), "collision mesh {name} has no solid triangles");
    let positions: Vec<[f32; 3]> = col_positions.iter().map(rot).collect();
    Ok(MeshData {
        name: COLLISION_MESH_NAME.to_string(),
        normals: vec![[0.0, 1.0, 0.0]; positions.len()],
        uvs: vec![[0.0, 0.0]; positions.len()],
        primitives: vec![PrimitiveData { indices, material_idx: 0, extras: None }],
        positions,
    })
}

/// Parses an EQG collision hull (`col_*.mod`) into vertex positions and triangle indices.
/// A hull has no real materials (its triangles reference the `0xffffffff` sentinel), so none of
/// the visual converter's material checks apply. Triangles the native default collision query
/// skips (the passable flag, see [`crate::eqg::surface::assess`]) are dropped.
fn parse_eqg_collision(b: &[u8]) -> Result<(Vec<[f32; 3]>, Vec<u32>)> {
    let raw = libeq_eqg::mesh::parse(b).context("parsing EQG collision geometry")?;
    let mut positions = Vec::with_capacity(raw.vertices.len());
    for (index, vertex) in raw.vertices.iter().enumerate() {
        anyhow::ensure!(
            vertex.position.iter().all(|value| value.is_finite()),
            "EQG collision vertex {index} has a non-finite position"
        );
        positions.push(vertex.position);
    }
    let mut indices = Vec::with_capacity(raw.triangles.len() * 3);
    for (index, triangle) in raw.triangles.iter().enumerate() {
        anyhow::ensure!(
            triangle.vertex_indices.iter().all(|&i| (i as usize) < positions.len()),
            "EQG collision triangle {index} references a vertex out of range"
        );
        let solid = crate::eqg::surface::assess(
            triangle.material_index, raw.materials.len(), triangle.flags,
        ).default_collision_query_candidate;
        let [a, b, c] = triangle.vertex_indices.map(|i| positions[i as usize]);
        let cross = [
            (b[1] - a[1]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[1] - a[1]),
            (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]),
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]),
        ];
        let degenerate = cross.iter().map(|v| v * v).sum::<f32>() <= 1e-12;
        if solid && !degenerate {
            indices.extend_from_slice(&triangle.vertex_indices);
        }
    }
    Ok((positions, indices))
}

/// The name of the baked collision mesh in a model glb; the same name the zone bake uses.
const COLLISION_MESH_NAME: &str = "__collision__";

/// Returns the archive entry holding the authored collision hull of `mesh_name`: `col_` plus the
/// visual mesh's own name (`shi.mod` -> `col_shi.mod`), matched without regard to case.
fn collision_mesh_name(filenames: &[String], mesh_name: &str) -> Option<String> {
    let want = format!("col_{}", mesh_name.to_lowercase());
    filenames.iter().find(|f| f.to_lowercase() == want).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collision_hull_is_found_by_its_col_prefix_without_regard_to_case() {
        let files = vec!["Shi.mod".to_string(), "COL_SHI.MOD".to_string(), "shi.lod".to_string()];
        assert_eq!(collision_mesh_name(&files, "Shi.mod").as_deref(), Some("COL_SHI.MOD"));
        assert_eq!(collision_mesh_name(&files[..1], "Shi.mod"), None);
    }

    /// issue #26: the head-skin face-variant path is for Luclin PLAYER races only.
    /// Numbered "global" archives (global2_chr, …) hold old-world creatures (bear,
    /// wolf); their numeric "code" must NOT be treated as a race code, or a creature
    /// material ending in "HE000{N}" (e.g. the bear's BEAHE0001_MDF) gets mistaken for
    /// a Luclin face region and rendered white / with a collapsed head.
    #[test]
    fn race_code_only_for_alphabetic_player_races() {
        let rc = |p: &str| race_code_from_archive(Path::new(p));
        // Luclin player-race archives → real race codes.
        assert_eq!(rc("globalelf_chr.s3d"), Some("elf".to_string()));
        assert_eq!(rc("globalhum_chr.s3d"), Some("hum".to_string()));
        // Numbered creature globals → no race code (was the #26 bug: returned "2").
        assert_eq!(rc("global2_chr.s3d"), None);
        assert_eq!(rc("global21_chr.s3d"), None);
        // Non-global archives never yield a race code.
        assert_eq!(rc("blackburrow_chr.s3d"), None);
    }

    /// eqoxide#213: invisible boundary render methods must be detected so the zone baker can
    /// skip them from render output (the native client never draws them). Raw values are the
    /// wire encodings: bit31 set = UserDefined(material_type in low bits), clear = Standard
    /// (draw_style in bits 0-1; 0 = Transparent = "not drawn" — qeynos's boundary shell).
    #[test]
    fn detects_invisible_render_methods() {
        // Standard, draw_style=Transparent (raw 0) — the qeynos sky-lid/underworld shell.
        assert!(is_invisible_render_method(&RenderMethod::from_u32(0x0000_0000)));
        // Standard, draw_style=Solid — ordinary drawn geometry.
        assert!(!is_invisible_render_method(&RenderMethod::from_u32(0x0000_0003)));
        // UserDefined Boundary (0x0) — invisible boundary material.
        assert!(is_invisible_render_method(&RenderMethod::from_u32(0x8000_0000)));
        // UserDefined Diffuse (0x1) — the standard drawn material.
        assert!(!is_invisible_render_method(&RenderMethod::from_u32(0x8000_0001)));
        // UserDefined Transparent50 (0x5) — semi-transparent but DRAWN (blend).
        assert!(!is_invisible_render_method(&RenderMethod::from_u32(0x8000_0005)));
        // UserDefined TransparentMaskedPassable (0x7) — foliage cutout, drawn.
        assert!(!is_invisible_render_method(&RenderMethod::from_u32(0x8000_0007)));
        // UserDefined InvisibleUnknown (0x53) — invisible.
        assert!(is_invisible_render_method(&RenderMethod::from_u32(0x8000_0053)));
    }

    /// Build a minimal uncompressed 8bpp BMP (BITMAPINFOHEADER) with the given
    /// palette and one row of pixel indices. Used to test keyed-alpha decoding.
    fn make_bmp_8bpp(width: usize, palette: &[[u8; 3]], indices: &[u8]) -> Vec<u8> {
        assert_eq!(indices.len(), width); // single row for the test
        let colors = 256usize;
        let palette_bytes = colors * 4;
        let row_stride = (width + 3) & !3;
        let pixel_offset = 14 + 40 + palette_bytes;
        let file_size = pixel_offset + row_stride;
        let mut b = vec![0u8; file_size];
        b[0..2].copy_from_slice(b"BM");
        b[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
        b[10..14].copy_from_slice(&(pixel_offset as u32).to_le_bytes());
        b[14..18].copy_from_slice(&40u32.to_le_bytes()); // DIB header size
        b[18..22].copy_from_slice(&(width as i32).to_le_bytes());
        b[22..26].copy_from_slice(&1i32.to_le_bytes()); // height = 1 (bottom-up)
        b[26..28].copy_from_slice(&1u16.to_le_bytes()); // planes
        b[28..30].copy_from_slice(&8u16.to_le_bytes()); // bpp
        b[30..34].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
        b[46..50].copy_from_slice(&(colors as u32).to_le_bytes()); // colors used
        let pal = 14 + 40;
        for (i, c) in palette.iter().enumerate() {
            let p = pal + i * 4;
            b[p] = c[2]; // B
            b[p + 1] = c[1]; // G
            b[p + 2] = c[0]; // R
        }
        b[pixel_offset..pixel_offset + width].copy_from_slice(indices);
        b
    }

    #[test]
    fn masked_bmp_keys_out_palette_index_zero() {
        // palette[0] = transparent key color (magenta), palette[1] = opaque green.
        let palette = [[255u8, 0, 255], [0, 200, 0]];
        // row: index 0,1,0 -> transparent, opaque, transparent
        let bmp = make_bmp_8bpp(3, &palette, &[0, 1, 0]);
        let img = decode_bmp_keyed(&bmp).expect("decoded");
        assert_eq!(img.get_pixel(0, 0)[3], 0, "index 0 -> alpha 0");
        assert_eq!(img.get_pixel(1, 0)[3], 255, "index 1 -> opaque");
        assert_eq!(img.get_pixel(2, 0)[3], 0, "index 0 -> alpha 0");
        // opaque pixel keeps its palette color
        assert_eq!(&img.get_pixel(1, 0).0[..3], &[0, 200, 0]);
    }

    /// A texture blob that is present in an archive but cannot be decoded must be
    /// an error, not a silent `None` that the caller turns into an untextured
    /// material. (Old `try_load_image` swallowed every decode failure via `.ok()?`.)
    #[test]
    fn encode_texture_png_errors_on_undecodable_blob() {
        assert!(encode_texture_png(b"not an image at all", AlphaMode::Opaque, "junk.bmp").is_err());
    }

    #[test]
    fn encode_texture_png_reencodes_bmp_as_png() {
        let bmp = make_bmp_8bpp(2, &[[10, 20, 30], [40, 50, 60]], &[0, 1]);
        let png = encode_texture_png(&bmp, AlphaMode::Opaque, "t.bmp").expect("bmp re-encodes");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "output must be a PNG");
    }

    /// #50 DRY: `write_glb` is a thin wrapper over `write_glb_instanced` that
    /// supplies one identity node per mesh. Pin that the wrapper emits
    /// byte-identical output to calling the instanced writer directly with
    /// identity `NodeDef`s, so folding the two writers together cannot quietly
    /// change a model bake.
    #[test]
    fn write_glb_equals_instanced_with_identity_nodes() {
        fn mesh(name: &str, base: f32) -> MeshData {
            MeshData {
                name: name.into(),
                positions: vec![[base, 0.0, 0.0], [base + 1.0, 0.0, 0.0], [base, 1.0, 0.0]],
                normals: vec![[0.0, 0.0, 1.0]; 3],
                uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                primitives: vec![PrimitiveData {
                    indices: vec![0, 1, 2],
                    material_idx: 0,
                    extras: None,
                }],
            }
        }
        // Two meshes so node count and ordering actually matter.
        let meshes = vec![mesh("alpha", 0.0), mesh("beta", 10.0)];
        let materials = vec![MaterialData {
            name: "m".into(),
            texture_idx: Some(0),
            base_color: [1.0, 1.0, 1.0, 1.0],
            alpha_mode: AlphaMode::Opaque,
            anim: None,
        }];
        let textures = vec![TextureData { name: "t".into(), png_bytes: vec![1, 2, 3, 4, 5] }];

        let dir = std::env::temp_dir();
        let direct = dir.join("eqoxide_wraptest_direct.glb");
        let via_nodes = dir.join("eqoxide_wraptest_instanced.glb");
        write_glb(&direct, &meshes, &materials, &textures).unwrap();
        let nodes: Vec<NodeDef> = (0..meshes.len())
            .map(|mesh_idx| NodeDef { mesh_idx, matrix: None })
            .collect();
        write_glb_instanced(&via_nodes, &meshes, &materials, &textures, &nodes).unwrap();

        assert_eq!(
            std::fs::read(&direct).unwrap(),
            std::fs::read(&via_nodes).unwrap(),
            "write_glb must be byte-identical to write_glb_instanced with identity nodes"
        );
    }

    #[test]
    fn alpha_mode_maps_material_types() {
        let masked = RenderMethod::UserDefined { material_type: MaterialType::TransparentMasked };
        assert_eq!(alpha_mode_from_render(&masked), AlphaMode::Masked);
        let blend = RenderMethod::UserDefined { material_type: MaterialType::Transparent50 };
        assert_eq!(alpha_mode_from_render(&blend), AlphaMode::Blend(500));
        let add = RenderMethod::UserDefined { material_type: MaterialType::TransparentAdditive };
        assert_eq!(alpha_mode_from_render(&add), AlphaMode::Additive);
        let diffuse = RenderMethod::UserDefined { material_type: MaterialType::Diffuse };
        assert_eq!(alpha_mode_from_render(&diffuse), AlphaMode::Opaque);
    }

    #[test]
    fn split_hair_face_by_head_bone_binding() {
        // Bones: 7 = head, 25 = a facial bone (nose). A triangle fully on the head
        // bone is painted-hair scalp; a triangle touching the facial bone is skin.
        let mut head = vec![false; 30];
        head[7] = true;
        let mut face = vec![false; 30];
        face[25] = true;
        let bones = HeadBones { head, face };
        // verts 0,1,2 on head bone; vert 3 on the nose bone.
        let joints = vec![7u16, 7, 7, 25];
        // tri A (0,1,2) pure head → hair; tri B (1,2,3) touches nose → face.
        let idxs = vec![0u32, 1, 2, 1, 2, 3];

        let (hair, facial) = split_hair_face(&idxs, &joints, &bones);

        assert_eq!(hair, vec![0, 1, 2], "pure head-bone tri is scalp hair");
        assert_eq!(facial, vec![1, 2, 3], "facial-bone tri is skin");
    }

    #[test]
    fn masked_material_emits_mask_alphamode() {
        let mat = MaterialData {
            name: "leaf".into(), texture_idx: Some(0),
            base_color: [1.0, 1.0, 1.0, 1.0], alpha_mode: AlphaMode::Masked, anim: None,
        };
        let j = material_to_gltf(&mat);
        assert_eq!(j["alphaMode"], "MASK");
        assert_eq!(j["alphaCutoff"], 0.5);
    }

    #[test]
    fn anim_donor_maps_reskin_races_to_human() {
        // Male reskins -> human male; female -> human female.
        for c in ["DAM", "HIM", "HAM", "ERM"] {
            assert_eq!(anim_donor(c), Some(("globalhum_chr.s3d", "HUM")), "{c}");
        }
        for c in ["DAF", "HIF", "HAF", "ERF"] {
            assert_eq!(anim_donor(c), Some(("globalhuf_chr.s3d", "HUF")), "{c}");
        }
        // Case-insensitive.
        assert_eq!(anim_donor("dam"), Some(("globalhum_chr.s3d", "HUM")));
        // Races that ship their own animations have no donor.
        for c in ["HUM", "BAM", "ELM", "OGM", "TRM"] {
            assert_eq!(anim_donor(c), None, "{c}");
        }
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/row.eqg"]
    fn eqg_rowboat_converts_to_a_boat_shaped_glb() {
        // The Rowboat NPC model (race 502) is an EQG static mesh; convert it and sanity-check the
        // output is a plausible boat: one mesh with hundreds of verts and a longer-than-tall bbox.
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2/row.eqg"));
        if !inp.exists() { eprintln!("skip: {inp:?} missing"); return; }
        let out = std::env::temp_dir().join("eqoxide_test_row.glb");
        super::eqg_to_glb_model(&inp, &out).unwrap();

        let (gdoc, buffers, _imgs) = gltf::import(&out).unwrap();
        let mesh = gdoc.meshes().next().expect("one mesh");
        let mut nverts = 0usize;
        let (mut minx, mut maxx, mut miny, mut maxy) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for prim in mesh.primitives() {
            let r = prim.reader(|b| Some(&buffers[b.index()]));
            for p in r.read_positions().unwrap() {
                nverts += 1;
                minx = minx.min(p[0]); maxx = maxx.max(p[0]);
                miny = miny.min(p[1]); maxy = maxy.max(p[1]);
            }
        }
        assert!(nverts > 100, "rowboat should have a real mesh, got {nverts} verts");
        assert!((maxx - minx) > (maxy - miny), "a boat is longer than it is tall: {}x{}", maxx - minx, maxy - miny);
    }

    /// issue #50 end-to-end: converting the same EQG archive twice must produce a
    /// byte-identical GLB, or the content-addressed store re-publishes `common`
    /// (and every client re-syncs it) on every unchanged bake.
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/row.eqg"]
    fn eqg_conversion_is_byte_deterministic() {
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2/row.eqg"));
        if !inp.exists() { eprintln!("skip: {inp:?} missing"); return; }
        let dir = std::env::temp_dir();
        let a = dir.join("eqoxide_test_row_det_a.glb");
        let b = dir.join("eqoxide_test_row_det_b.glb");
        super::eqg_to_glb_model(&inp, &a).unwrap();
        super::eqg_to_glb_model(&inp, &b).unwrap();
        assert_eq!(
            std::fs::read(&a).unwrap(),
            std::fs::read(&b).unwrap(),
            "re-converting an unchanged archive must be byte-for-byte stable"
        );
    }

    /// issue #50: grouping EQG triangles into per-material primitives must be
    /// deterministic — primitives ordered by ascending material index, each
    /// gathering its triangles in encounter order — so re-converting an unchanged
    /// archive yields a byte-identical GLB and the CAS store treats it as a no-op.
    /// The old `HashMap` grouping emitted primitives in hash-seed order, giving
    /// `common` a fresh digest on every bake.
    #[test]
    fn eqg_primitives_group_by_material_in_ascending_index_order() {
        // Triangles reference materials 5,4,3,2,1,0 (descending), and material 2
        // twice, so a hash-order regression has ~1/720 odds of passing by luck.
        let tris: Vec<(u32, u32, u32, usize)> = vec![
            (0, 1, 2, 5),
            (3, 4, 5, 4),
            (6, 7, 8, 3),
            (9, 10, 11, 2),
            (12, 13, 14, 1),
            (15, 16, 17, 0),
            (18, 19, 20, 2),
        ];
        let prims = primitives_by_material(&tris);
        assert_eq!(
            prims.iter().map(|p| p.material_idx).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4, 5],
            "primitives must be ordered by material index"
        );
        let m2 = prims.iter().find(|p| p.material_idx == 2).unwrap();
        assert_eq!(
            m2.indices,
            vec![9, 10, 11, 18, 19, 20],
            "a material's triangles stay in encounter order"
        );
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/globalhuf_chr.s3d"]
    fn skinned_glb_joints_carry_bone_names_including_attach_points() {
        // The client attaches held weapons to the rig's dedicated attachment bones
        // (R_POINT = primary hand, L_POINT = left hand, SHIELD_POINT = shield), so
        // every joint node must carry its WLD bone name in the glTF `name` field.
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2/globalhuf_chr.s3d"));
        if !inp.exists() { eprintln!("skip: {inp:?} missing"); return; }
        let out = std::env::temp_dir().join("eqoxide_test_huf_joint_names.glb");
        convert_s3d_to_glb_skinned(&inp, &out, None).unwrap();

        let (gdoc, _buffers, _imgs) = gltf::import(&out).unwrap();
        let skin = gdoc.skins().next().expect("skin present");
        let names: Vec<String> = skin.joints()
            .map(|n| n.name().unwrap_or("").to_uppercase())
            .collect();
        let named = names.iter().filter(|n| !n.is_empty()).count();
        assert_eq!(named, names.len(), "every joint must be named, got {named}/{}", names.len());
        for suffix in ["R_POINT", "L_POINT", "SHIELD_POINT"] {
            assert!(
                names.iter().any(|n| n.ends_with(suffix)),
                "expected a joint ending in {suffix}; sample: {:?}", &names[..names.len().min(8)]
            );
        }
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/globalhum_chr.s3d"]
    fn skinned_conversion_is_centered_grounded() {
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2/globalhum_chr.s3d"));
        let out = std::path::PathBuf::from("/tmp/test_hum_norm.glb");
        convert_s3d_to_glb_skinned(&inp, &out, None).unwrap();

        // Re-parse with the gltf crate and confirm the root node carries a positive
        // eq_height in its extras.
        let (doc, _buffers, _images) = gltf::import(&out).unwrap();
        let root = doc.nodes().next().expect("at least one node");
        let extras = root.extras().as_ref().expect("root node extras present");
        let v: serde_json::Value = serde_json::from_str(extras.get()).unwrap();
        let eq_height = v["eq_height"].as_f64().expect("eq_height field present");
        assert!(eq_height > 0.0, "eq_height should be > 0, got {eq_height}");
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/globalhuf_chr.s3d"]
    fn face_variants_split_into_tinted_hair_and_untinted_skin() {
        // The RoF2 client swaps head regions 1/4/5 by spawn.face (hesk{F}{N}),
        // and hair is the painted scalp portion tinted by haircolor. Each face
        // variant must emit a scalp prim tagged eq_head_part:"hair" plus a facial
        // skin prim, both keyed by eq_face; the crown strip (fixed region 2 on the
        // huf model) must be tagged as always-visible hair.
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2/globalhuf_chr.s3d"));
        if !inp.exists() { eprintln!("skip: {inp:?} missing"); return; }
        let out = std::env::temp_dir().join("eqoxide_test_huf_face_hair.glb");
        convert_s3d_to_glb_skinned(&inp, &out, None).unwrap();

        let (gdoc, _buffers, _imgs) = gltf::import(&out).unwrap();
        let mesh = gdoc.meshes().next().unwrap();
        let mats: Vec<_> = gdoc.materials().collect();

        let mut hair_faces = std::collections::BTreeSet::new();
        let mut skin_faces = std::collections::BTreeSet::new();
        let mut crown_hair_prims = 0;
        for p in mesh.primitives() {
            let ex: serde_json::Value = match p.extras().as_ref() {
                Some(e) => serde_json::from_str(e.get()).unwrap(),
                None => continue,
            };
            let is_hair = ex["eq_head_part"].as_str() == Some("hair");
            match ex["eq_face"].as_u64() {
                Some(f) => {
                    if f == 0 {
                        assert!(ex["eq_default_hidden"].is_null(), "face 0 is default-visible");
                    } else {
                        assert_eq!(ex["eq_default_hidden"].as_bool(), Some(true),
                            "face {f} variants are default-hidden");
                    }
                    if is_hair { hair_faces.insert(f as u8); } else { skin_faces.insert(f as u8); }
                }
                None => {
                    assert!(is_hair, "untagged extras only appear on always-visible crown hair");
                    assert!(ex["eq_default_hidden"].is_null(), "crown hair is always visible");
                    crown_hair_prims += 1;
                }
            }
        }
        assert_eq!(hair_faces, (0u8..=7).collect(), "8 face variants of scalp hair");
        assert_eq!(skin_faces, (0u8..=7).collect(), "8 face variants of facial skin");
        assert!(crown_hair_prims >= 1, "huf region 2 (crown strip) tagged as hair");

        // No synthetic geometry: hair prims must not reference vertices beyond the
        // base mesh (the old shell hack duplicated + offset scalp verts).
        // Ear region (hesk06) stays untinted skin: its prim carries no extras.
        let ear_mat = mats.iter().position(|m| m.name() == Some("hufhesk06"))
            .expect("ear material hufhesk06 present");
        for p in mesh.primitives().filter(|p| p.material().index() == Some(ear_mat)) {
            assert!(p.extras().is_none() || {
                let v: serde_json::Value = serde_json::from_str(p.extras().as_ref().unwrap().get()).unwrap();
                v["eq_head_part"].is_null() && v["eq_face"].is_null()
            }, "ear region must stay untagged skin");
        }
    }

    // ── head region detection unit tests ─────────────────────────────────────

    #[test]
    fn head_region_detects_he000n_pattern() {
        // head_region_from_material_name matches {RACE}HE000{N}_MDF, N=1..8.
        for (name, expected) in [
            ("ELFHE0001_MDF", Some(1u8)),
            ("ELFHE0002_MDF", Some(2)),
            ("ELFHE0008_MDF", Some(8)),
            ("HUMHE0003_MDF", Some(3)),
            ("HUFHE0007_MDF", Some(7)),
            ("elfhe0001_mdf", Some(1)), // case-insensitive
            // Non-head materials must NOT match.
            ("ELFCH0001_MDF", None),     // chest
            ("ELFHE0000_MDF", None),     // N=0 does not exist
            ("ELFHE0009_MDF", None),     // N=9 does not exist
            ("ELFHE0011_MDF", None),     // hair color variant, NOT a base head region
        ] {
            assert_eq!(
                head_region_from_material_name(name),
                expected,
                "head_region_from_material_name({name:?})"
            );
        }
    }

    #[test]
    fn head_material_prefix_extracts_race_gender_code() {
        // The race/sex code that the head-skin *texture* files use is the prefix
        // of the material name, not the archive stem. For `global{code}_chr.s3d`
        // the two agree; for `globalfroglok_chr.s3d` they do not (textures are
        // `fro*` / `frg*`, material is `FROHE000N_MDF`).
        for (name, expected) in [
            ("ELFHE0002_MDF", Some("elf".to_string())),
            ("FROHE0002_MDF", Some("fro".to_string())),
            ("FRGHE0004_MDF", Some("frg".to_string())),
            ("FRMHE0001_MDF", Some("frm".to_string())),
            ("HUFHE0007_MDF", Some("huf".to_string())),
            ("elfhe0001_mdf", Some("elf".to_string())), // case-insensitive
            ("ELFCH0001_MDF", None),                    // not a head region
            ("ELFHE0011_MDF", None),                    // hair colour variant, not a base region
        ] {
            assert_eq!(head_material_prefix(name), expected, "head_material_prefix({name:?})");
        }
    }

    #[test]
    fn race_code_extraction_from_path() {
        use std::path::PathBuf;
        assert_eq!(race_code_from_archive(&PathBuf::from("globalelf_chr.s3d")), Some("elf".into()));
        assert_eq!(race_code_from_archive(&PathBuf::from("globalhum_chr.s3d")), Some("hum".into()));
        assert_eq!(race_code_from_archive(&PathBuf::from("globalhuf_chr.s3d")), Some("huf".into()));
        assert_eq!(race_code_from_archive(&PathBuf::from("globalelm_chr.s3d")), Some("elm".into()));
        assert_eq!(race_code_from_archive(&PathBuf::from("/path/to/globaldaf_chr.s3d")), Some("daf".into()));
        // Non-character archives return None or an arbitrary code (don't crash).
        assert_eq!(race_code_from_archive(&PathBuf::from("qeynos.s3d")), None);
    }

    /// Full integration test: convert globalelf_chr.s3d and verify that the
    /// resulting GLB has face-variant primitives (eq_face F=0..7, each with a
    /// hesk{F}{N} material) and that all 8 head region materials are present
    /// (confirming ears/teeth/mouth are not dropped).
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/globalelf_chr.s3d"]
    fn elf_glb_has_all_head_regions_and_face_extras() {
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(
            format!("{home}/eq_assets/everquest_rof2/globalelf_chr.s3d")
        );
        if !inp.exists() { eprintln!("skip: {inp:?} missing"); return; }
        let out = std::path::PathBuf::from("/tmp/test_elf_ears_face.glb");
        convert_s3d_to_glb_skinned(&inp, &out, None).unwrap();

        let (doc, _buffers, _images) = gltf::import(&out).unwrap();
        let mesh = doc.meshes().next().expect("at least one mesh");
        let mats: Vec<_> = doc.materials().collect();

        // Each face F=0..7 must appear on ≥1 primitive per swappable region (elf
        // has 3 swappable regions × up to 2 sub-prims each after the hair split).
        for f in 0u8..=7 {
            let count = mesh.primitives().filter(|p| {
                p.extras().as_ref().and_then(|e| {
                    let v: serde_json::Value = serde_json::from_str(e.get()).ok()?;
                    v["eq_face"].as_u64().map(|x| x == f as u64)
                }).unwrap_or(false)
            }).count();
            assert!(count >= 3,
                "eq_face:{} should have ≥3 primitives, found {}", f, count);
        }

        // F=0 must NOT have eq_default_hidden; F≥1 must have eq_default_hidden:true.
        for prim in mesh.primitives() {
            if let Some(raw) = prim.extras().as_ref() {
                let v: serde_json::Value = serde_json::from_str(raw.get()).unwrap();
                if let Some(f) = v["eq_face"].as_u64() {
                    if f == 0 {
                        assert!(v["eq_default_hidden"].is_null(),
                            "eq_face:0 must not have eq_default_hidden");
                    } else {
                        assert_eq!(v["eq_default_hidden"].as_bool(), Some(true),
                            "eq_face:{} must have eq_default_hidden:true", f);
                    }
                }
            }
        }

        // All 8 fixed/base head region materials must exist with ≥1 primitive.
        for region_mat in &["elfhesk02", "elfhesk03", "elfhesk06", "elfhesk07", "elfhesk08"] {
            let mat_idx = mats.iter().position(|m| m.name() == Some(region_mat))
                .unwrap_or_else(|| panic!("head region material '{}' not found", region_mat));
            let prim_count = mesh.primitives()
                .filter(|p| p.material().index() == Some(mat_idx))
                .count();
            assert!(prim_count > 0, "no primitive for head region material '{}'", region_mat);
        }
    }

    /// #50 follow-up: `globalfroglok_chr.s3d` ships no `hesk` head-skin texture
    /// family and its texture prefix (`fro`/`frg`) differs from the archive stem
    /// (`froglok`), so the reconstructed `froglokhesk0N` names resolve to
    /// nothing. Before the fix the conversion aborted on the first fixed head
    /// region; the model had been shipping with an untextured white head. After
    /// the fix every head-region material resolves (from `{prefix}he000{N}`) and
    /// the conversion succeeds.
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/globalfroglok_chr.s3d"]
    fn froglok_glb_bakes_with_a_textured_head() {
        let home = std::env::var("HOME").unwrap();
        let inp = std::path::PathBuf::from(
            format!("{home}/eq_assets/everquest_rof2/globalfroglok_chr.s3d")
        );
        if !inp.exists() { eprintln!("skip: {inp:?} missing"); return; }
        let out = std::env::temp_dir().join("test_froglok_head.glb");
        convert_s3d_to_glb_skinned(&inp, &out, None).unwrap();

        let (doc, _buffers, images) = gltf::import(&out).unwrap();
        assert!(!images.is_empty(), "froglok GLB must carry textures");

        // Every head-region material (name ends `he000{N}` or matches `hesk{F}{N}`)
        // must resolve to a texture — no untextured white head regions.
        let head_mats: Vec<_> = doc.materials()
            .filter(|m| m.name().is_some_and(|n| {
                let n = n.to_lowercase();
                n.contains("hesk") || (n.contains("he00") && n.len() >= 8)
            }))
            .collect();
        assert!(!head_mats.is_empty(), "expected ≥1 head-region material in froglok GLB");
        for m in &head_mats {
            assert!(
                m.pbr_metallic_roughness().base_color_texture().is_some(),
                "head region material {:?} has no texture", m.name()
            );
        }
    }
}

#[cfg(test)]
mod weapons_glb_tests {
    use super::*;
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/gequip*.s3d"]
    fn bakes_named_weapon_meshes() {
        let home = std::env::var("HOME").unwrap();
        let raw = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2"));
        if !raw.join("gequip.s3d").exists() { eprintln!("skip"); return; }
        let out = std::env::temp_dir().join("weapons_test.glb");
        let archives = ["gequip.s3d","gequip2.s3d","gequip3.s3d","gequip4.s3d","gequip5.s3d","gequip6.s3d","gequip7.s3d","gequip8.s3d"];
        assert!(bake_weapons_glb(&raw, &archives, &out).unwrap());
        let (doc, _b, _i) = gltf::import(&out).unwrap();
        // Meshes must be keyed by bare IT#### (suffix stripped), not IT####_DMSPRITEDEF.
        assert!(
            doc.meshes().any(|m| m.name().map_or(false, |n| n.starts_with("IT") && !n.contains('_'))),
            "weapon meshes must be bare IT#### (no _DMSPRITEDEF suffix)"
        );
    }
}

/// Whether a classic `.bmp` equip texture must be SKIPPED because the Luclin
/// generation already owns its PNG name.
///
/// Encodes the issue #520 rule. Equip textures share a flat `humch0001.png`
/// namespace, but the CLASSIC multi-race `global_chr.s3d` ships `.bmp` body
/// textures laid out for the classic mesh's UVs, while the per-race Luclin
/// `global<race>_chr.s3d` archives ship same-named `.dds` textures laid out for
/// the Luclin mesh's UVs. The client renders the LUCLIN player meshes, so the
/// Luclin `.dds` is the correct atlas. A plain first-wins dedup let
/// `global_chr.s3d` (sorts first alphabetically) shadow every colliding Luclin
/// body texture, so the Luclin mesh sampled the classic atlas and mis-rendered
/// (the tunic's below-belt skirt — drawn on the upper-leg region `humlg0001` —
/// showed classic leggings, and the yoke/lacing `humch0002` had wrong colors).
///
/// Rule: **a Luclin `.dds` OWNS its name; a classic `.bmp` of that name yields.**
/// This also fixes the trim pieces whose Luclin texture is a transparent stub
/// (e.g. `humch0001.dds` is 8×8 all-alpha): the stub is filtered out AND classic
/// is suppressed, so NO texture is served → the client's cloth overlay falls back
/// to bare skin, which is the authentic Luclin look (a plain "Luclin .dds wins"
/// dedup would miss this, since the filtered stub leaves the classic `.bmp` to
/// leak). `candidate_is_dds` = this texture's source is a Luclin `.dds`;
/// `luclin_owns_name` = some `.dds` of this PNG name ships anywhere in the set.
fn classic_bmp_yields_to_luclin(candidate_is_dds: bool, luclin_owns_name: bool) -> bool {
    !candidate_is_dds && luclin_owns_name
}

/// The Luclin-generation multi-model character archive.
const LUCLIN_CHR_ARCHIVE: &str = "global6_chr.s3d";

/// Lowercase model codes whose GLB this build bakes out of [`LUCLIN_CHR_ARCHIVE`],
/// read straight off the bake table so the suppression below cannot drift away
/// from what was actually baked: re-source a model back to a classic archive and
/// its classic textures start being served again in the same edit.
fn luclin_baked_model_codes() -> Vec<String> {
    crate::build::COMMON_MODELS
        .iter()
        .filter(|(archive, _, _)| archive.eq_ignore_ascii_case(LUCLIN_CHR_ARCHIVE))
        .filter_map(|(_, code, _)| code.map(|c| c.to_ascii_lowercase()))
        .collect()
}

/// Whether an equip texture must be SKIPPED because it is CLASSIC art belonging to
/// a model whose mesh we bake from the Luclin generation (issue #704).
///
/// [`classic_bmp_yields_to_luclin`] only fires on a name COLLISION — a classic
/// `.bmp` that some Luclin `.dds` also ships. That is enough for the player races,
/// whose two generations author the same texture set. It is not enough for `SKE`
/// (Skeleton), whose GLB moved to the 47-bone Luclin rig in #704, because the two
/// generations author *different* sets. Measured over the archives
/// `build::equip_archives` scans:
///  • classic `global_chr.s3d` ships 26 `ske*.bmp` — a base tier (`ske??00xx`) and
///    an armour tier (`ske??01xx`), at 16×16–128×128;
///  • Luclin `global6_chr.s3d` ships 7 `ske*.dds`, base tier ONLY, at 128×256–256×256.
/// Only 4 names appear in both, so the collision rule leaves the other 22 classic
/// textures served — laid out for the 25-bone mesh's UVs, on a mesh that is now the
/// 47-bone one. And they are reachable: for a nonzero armour material `m` the client
/// builds `ske{region}{m:02}{variant:02}`, which for every region that still parses
/// lands exactly in the classic-only `ske??01xx` tier. Suppressing them makes that
/// lookup MISS, and a miss falls back to the model's own baked texture — which is
/// what the native client does with an armoured skeleton, no Luclin armour tier for
/// this model being authored anywhere in the install.
///
/// Rule: **a model baked from the Luclin archive is served Luclin textures only.**
/// Today this is `SKE` and `WOL`; `WOL` is a measured no-op (its 36 textures are all
/// Luclin `.dds` — there is no classic wolf art to suppress).
fn luclin_baked_model_rejects_classic(
    stem: &str,
    candidate_is_dds: bool,
    luclin_baked_codes: &[String],
) -> bool {
    !candidate_is_dds && luclin_baked_codes.iter().any(|code| stem.starts_with(code.as_str()))
}

/// Extract every BMP/DDS texture from the given S3D archives, decode to RGBA,
/// filter out ≤8×8 all-alpha "stub" placeholder textures, and re-encode to PNG.
/// Returns `(name_lower_without_ext + ".png", png_bytes)` pairs, one per unique
/// PNG name (first-wins insertion order). Two generation rules apply: on a
/// classic-vs-Luclin name collision the Luclin `.dds` wins — see
/// [`classic_bmp_yields_to_luclin`] (issue #520) — and classic art belonging to a
/// model we bake from the Luclin archive is dropped outright, collision or not —
/// see [`luclin_baked_model_rejects_classic`] (issue #704).
pub(crate) fn extract_equip_textures(raw_dir: &Path, archives: &[&str]) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    use std::collections::HashSet;
    // Pre-pass: every PNG stem that ships as a Luclin `.dds` anywhere in the set.
    // A classic `.bmp` of any of these names must not be emitted (see the rule doc).
    let mut luclin_names: HashSet<String> = HashSet::new();
    for arch in archives {
        let p = raw_dir.join(arch);
        let Ok(file) = std::fs::File::open(&p) else { continue };
        let Ok(mut pfs) = libeq_pfs::PfsReader::open(file) else { continue };
        let Ok(names) = pfs.filenames() else { continue };
        for name in names {
            let lower = name.to_lowercase();
            if lower.ends_with(".dds") {
                luclin_names.insert(format!("{}.png", &lower[..lower.len() - 4]));
            }
        }
    }

    // #704: models baked from the Luclin archive are served Luclin textures only.
    let luclin_baked_codes = luclin_baked_model_codes();

    let mut out: Vec<(String, Vec<u8>)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for arch in archives {
        let p = raw_dir.join(arch);
        let Ok(file) = std::fs::File::open(&p) else { continue };
        let Ok(mut pfs) = libeq_pfs::PfsReader::open(file) else { continue };
        let Ok(names) = pfs.filenames() else { continue };
        for name in names {
            let lower = name.to_lowercase();
            let is_dds = lower.ends_with(".dds");
            let fmt = if lower.ends_with(".bmp") { image::ImageFormat::Bmp }
                      else if is_dds { image::ImageFormat::Dds } else { continue };
            let stem = format!("{}.png", &lower[..lower.len()-4]);
            // #520: a classic .bmp yields to a same-named Luclin .dds.
            if classic_bmp_yields_to_luclin(is_dds, luclin_names.contains(&stem)) { continue; }
            // #704: ...and classic art for a Luclin-baked model is skipped even when
            // no Luclin texture of that name exists to collide with it.
            if luclin_baked_model_rejects_classic(&stem, is_dds, &luclin_baked_codes) { continue; }
            if seen.contains(&stem) { continue; }
            let Ok(Some(bytes)) = pfs.get(&name) else { continue };
            let Ok(img) = image::load_from_memory_with_format(&bytes, fmt) else { continue };
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            if (w <= 8 && h <= 8) || rgba.pixels().all(|px| px.0[3] == 0) { continue; }
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(rgba).write_to(&mut png, image::ImageFormat::Png)?;
            seen.insert(stem.clone());
            out.push((stem, png.into_inner()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod equip_tex_tests {
    use super::*;

    /// issue #520: a classic `.bmp` equip texture must yield whenever the Luclin
    /// generation ships a `.dds` of the same name (the client renders Luclin player
    /// meshes, whose UVs need the Luclin atlas). Mutation-check: reverting the fix
    /// (dropping the suppression → `false` for the classic-with-Luclin-twin case)
    /// makes the first assertion go RED.
    #[test]
    fn classic_bmp_yields_when_luclin_owns_the_name() {
        // Load-bearing: a classic .bmp whose name a Luclin .dds also ships is skipped.
        assert!(classic_bmp_yields_to_luclin(false, true),
            "classic .bmp must yield to a same-named Luclin .dds (#520)");
        // A classic .bmp with NO Luclin twin is kept by THIS rule (classic-only art such as
        // cloaks). #704's rule is what removes the subset of those that belong to a
        // Luclin-baked model — see luclin_baked_model_rejects_classic.
        assert!(!classic_bmp_yields_to_luclin(false, false),
            "classic-only .bmp (no Luclin twin) must still be served");
        // A Luclin .dds is never suppressed by this rule, twin-name or not.
        assert!(!classic_bmp_yields_to_luclin(true, true), "Luclin .dds is never suppressed");
        assert!(!classic_bmp_yields_to_luclin(true, false), "Luclin .dds is never suppressed");
    }

    /// issue #520 (integration, asset-gated): scanning the classic `global_chr.s3d`
    /// together with the Luclin `globalhum_chr.s3d` (their natural alphabetical
    /// order, which the old first-wins dedup mishandled), the served body textures
    /// must be the LUCLIN ones. Covers the two reported symptoms directly:
    ///  • `humlg0001.png` (the below-belt skirt drawn on the upper-leg region) and
    ///    `humch0002.png` (yoke/lacing) must be byte-identical to the Luclin `.dds`,
    ///    NOT the classic `.bmp`.
    ///  • `humch0001.png` (Luclin ships an 8×8 all-alpha stub) must NOT be served at
    ///    all — so the client's cloth overlay falls back to bare skin (authentic),
    ///    instead of leaking classic's full-torso tunic onto a trim strip.
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/global_chr.s3d + globalhum_chr.s3d"]
    fn served_body_textures_are_luclin_not_classic() {
        let home = std::env::var("HOME").unwrap();
        let raw = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2"));
        if !raw.join("global_chr.s3d").exists() || !raw.join("globalhum_chr.s3d").exists() {
            eprintln!("skip"); return;
        }
        let get = |set: &[(String, Vec<u8>)], want: &str| set.iter()
            .find(|(n, _)| n == want).map(|(_, b)| b.clone());
        // Natural order: classic sorts first, but the fix must still serve Luclin.
        let served = extract_equip_textures(&raw, &["global_chr.s3d", "globalhum_chr.s3d"]).unwrap();
        for tex in ["humlg0001.png", "humch0002.png"] {
            let classic = get(&extract_equip_textures(&raw, &["global_chr.s3d"]).unwrap(), tex)
                .unwrap_or_else(|| panic!("classic global_chr has {tex}"));
            let luclin = get(&extract_equip_textures(&raw, &["globalhum_chr.s3d"]).unwrap(), tex)
                .unwrap_or_else(|| panic!("luclin globalhum_chr has {tex}"));
            assert_ne!(classic, luclin, "{tex}: classic and Luclin must differ (else no bug)");
            assert_eq!(get(&served, tex).unwrap(), luclin,
                "#520: served {tex} must be the Luclin .dds, not classic .bmp");
        }
        // Luclin's humch0001 is a transparent 8×8 stub → filtered; classic must be
        // suppressed too, so nothing is served (client shows skin under the overlay).
        assert!(get(&served, "humch0001.png").is_none(),
            "#520: humch0001 (Luclin transparent stub) must not be served as the classic tunic");
    }

    /// eqoxide#704: a model baked from the Luclin archive is served Luclin textures
    /// only. Mutation-check: dropping the `!candidate_is_dds` term makes the
    /// `skeche0001` assertion RED; dropping the prefix term makes the `humch0101`
    /// one RED; neutering the CALL SITE makes
    /// `skeleton_is_served_luclin_textures_only` RED.
    #[test]
    fn classic_art_for_a_luclin_baked_model_is_rejected() {
        let codes = luclin_baked_model_codes();
        // Derived from the bake table, not a literal: SKE's GLB is baked from the Luclin
        // archive (build.rs::skeleton_glb_baked_from_the_47_bone_rig pins that entry), so
        // its code must appear here. Re-source it and this list changes with it.
        assert!(codes.iter().any(|c| c == "ske"),
            "skeleton is baked from {LUCLIN_CHR_ARCHIVE}, so `ske` must be a Luclin-baked code; got {codes:?}");
        // Load-bearing: classic `.bmp` art for such a model is skipped even with no
        // same-named Luclin texture to collide with (the classic-only `ske??01xx` tier).
        assert!(luclin_baked_model_rejects_classic("skech0101.png", false, &codes),
            "classic skeleton armour art must not be served for the Luclin-baked mesh");
        // Classic art for a model we do NOT bake from the Luclin archive is untouched.
        assert!(!luclin_baked_model_rejects_classic("humch0101.png", false, &codes),
            "#704 must not touch models baked from their own generation's archive");
        // The Luclin textures themselves are of course kept.
        assert!(!luclin_baked_model_rejects_classic("skeche0001.png", true, &codes),
            "the Luclin .dds for a Luclin-baked model must be served");
    }

    /// eqoxide#704 (integration, asset-gated): after the skeleton GLB moved to the
    /// 47-bone Luclin rig, the served `ske*` texture set must be exactly the Luclin
    /// one. The classic armour tier (`ske??01xx`) is what the client's swap actually
    /// reaches for a nonzero armour material, and it is drawn for the 25-bone mesh's
    /// UVs — serving it would paint 32×32 classic art on a 256×256-UV Luclin mesh.
    /// Suppressed, the lookup misses and the client keeps the model's baked texture.
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/global_chr.s3d + global6_chr.s3d"]
    fn skeleton_is_served_luclin_textures_only() {
        let home = std::env::var("HOME").unwrap();
        let raw = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2"));
        if !raw.join("global_chr.s3d").exists() || !raw.join(LUCLIN_CHR_ARCHIVE).exists() {
            eprintln!("skip"); return;
        }
        // Reach control: the classic art this test asserts is ABSENT must really ship,
        // otherwise the absence assertions pass for the wrong reason (a typo'd name).
        let f = std::fs::File::open(raw.join("global_chr.s3d")).unwrap();
        let mut pfs = libeq_pfs::PfsReader::open(f).unwrap();
        let classic: Vec<String> = pfs.filenames().unwrap().iter().map(|n| n.to_lowercase()).collect();
        for want in ["skech0101.bmp", "skelg0101.bmp", "skehe0101.bmp", "skeft0101.bmp"] {
            assert!(classic.contains(&want.to_string()),
                "reach control: classic global_chr.s3d must ship {want}");
        }

        let served = extract_equip_textures(&raw, &["global_chr.s3d", LUCLIN_CHR_ARCHIVE]).unwrap();
        let ske: Vec<&String> = served.iter().map(|(n, _)| n).filter(|n| n.starts_with("ske")).collect();
        let mut got: Vec<&str> = ske.iter().map(|s| s.as_str()).collect();
        got.sort_unstable();
        assert_eq!(got, ["skear0001.png", "skeche0001.png", "skecl0001.png", "skeft0001.png",
                         "skehe0001.png", "skehn0001.png", "skelg0001.png"],
            "#704: only the Luclin skeleton textures may be served");
        // The base-tier legs texture IS reached (material 0 on a body region) and must be
        // the 256×256 Luclin art, not classic's 32×32 — i.e. #520 still holds here.
        let lg = served.iter().find(|(n, _)| n == "skelg0001.png").map(|(_, b)| b).unwrap();
        let img = image::load_from_memory(lg).unwrap();
        assert_eq!((img.width(), img.height()), (256, 256),
            "skelg0001 must be the Luclin atlas the 47-bone mesh's UVs address");
        // Classic-only art in general is untouched: scanning classic alone still serves
        // plenty, just nothing for a Luclin-baked model.
        let classic_only = extract_equip_textures(&raw, &["global_chr.s3d"]).unwrap();
        assert!(classic_only.len() > 100, "control: classic archive still serves its own art");
        assert!(!classic_only.iter().any(|(n, _)| n.starts_with("ske")),
            "#704: classic skeleton art must not be served from any archive");
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/global_chr.s3d"]
    fn extracts_named_pngs_skipping_stubs() {
        let home = std::env::var("HOME").unwrap();
        let raw = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2"));
        if !raw.join("global_chr.s3d").exists() { eprintln!("skip"); return; }
        let out = extract_equip_textures(&raw, &["global_chr.s3d"]).unwrap();
        assert!(!out.is_empty());
        assert!(out.iter().all(|(n,_)| n.ends_with(".png") && n == &n.to_lowercase()));
        // every emitted PNG decodes and is > 8x8 (stubs filtered)
        for (n, bytes) in out.iter().take(20) {
            let img = image::load_from_memory(bytes).unwrap_or_else(|_| panic!("decode {n}"));
            assert!(img.width() > 8 || img.height() > 8, "{n} should not be an 8x8 stub");
        }
    }

    /// eqoxide_asset_server#27: the gnoll (GNN) source has an L01 (walk) track only for the root
    /// bone, so the baked walk clip animated 1/26 joints → gnoll/orc/goblin/kobold T-posed while
    /// walking. gather_anims now repairs a degenerate clip from a sibling (L02 run). Assert the
    /// baked gnoll.glb's L01_walk animates ~as many joints as its other clips (not just the root).
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/blackburrow_chr.s3d"]
    fn gnoll_walk_clip_is_not_degenerate() {
        let home = std::env::var("HOME").unwrap();
        let src = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2/blackburrow_chr.s3d"));
        if !src.exists() { eprintln!("skip: blackburrow_chr.s3d missing"); return; }
        let out = std::env::temp_dir().join("eqoxide_test_gnoll.glb");
        s3d_to_glb_model(&src, &out, true, Some("GNN")).unwrap();

        let bytes = std::fs::read(&out).unwrap();
        let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        let anims = json["animations"].as_array().unwrap();

        let joints = |name_prefix: &str| -> usize {
            anims.iter()
                .find(|a| a["name"].as_str().unwrap_or("").starts_with(name_prefix))
                .map(|a| a["channels"].as_array().unwrap().iter()
                    .map(|c| c["target"]["node"].as_u64().unwrap())
                    .collect::<std::collections::BTreeSet<_>>().len())
                .unwrap_or(0)
        };
        let walk = joints("L01");
        let run = joints("L02");
        eprintln!("gnoll: L01_walk joints={walk}, L02_run joints={run}");
        assert!(run > 5, "sanity: run clip should animate many joints, got {run}");
        assert!(walk >= run, "walk clip must be repaired to animate the limbs (was 1 joint); got {walk} vs run {run}");
    }

    /// Read a baked GLB's animation clip names and per-clip animated-joint counts.
    #[cfg(test)]
    fn glb_clips(path: &std::path::Path) -> Vec<(String, usize)> {
        let bytes = std::fs::read(path).unwrap();
        let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        json["animations"].as_array().cloned().unwrap_or_default().iter().map(|a| {
            let joints = a["channels"].as_array().unwrap().iter()
                .map(|c| c["target"]["node"].as_u64().unwrap())
                .collect::<std::collections::BTreeSet<_>>().len();
            (a["name"].as_str().unwrap_or("").to_string(), joints)
        }).collect()
    }

    /// eqoxide#704: the served `skeleton.glb` had NO combat clip, so an attacking skeleton played
    /// a stand-in idle instead of a melee swing. The skeleton's combat animation ships in the
    /// animation-only archive `globalske_chr2.s3d` and is keyed to the 47-bone `SKE_HS_DEF`
    /// skeleton in `global6_chr.s3d` — not the 25-bone `SKE` in `global_chr.s3d` the bake used.
    ///
    /// Asserts three things, so a regression in EITHER half reddens it:
    ///   1. Baking SKE from `global6_chr.s3d` yields a `*_combat` clip (the supplement merge ran).
    ///   2. That clip animates most of the rig (it bound to real bones, not a stray handful).
    ///   3. CONTROL: the 25-bone `global_chr.s3d` SKE yields NO combat clip — i.e. the source
    ///      swap is load-bearing and the merge alone would not have fixed it.
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2/{global6_chr,globalske_chr2,global}_chr.s3d"]
    fn skeleton_combat_clip_comes_from_the_47_bone_rig_plus_supplement() {
        let home = std::env::var("HOME").unwrap();
        let raw = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2"));
        let (rig47, sup, rig25) = (
            raw.join("global6_chr.s3d"), raw.join("globalske_chr2.s3d"), raw.join("global_chr.s3d"),
        );
        for p in [&rig47, &sup, &rig25] {
            if !p.exists() { eprintln!("skip: {} missing", p.display()); return; }
        }

        let dir = tempfile::tempdir().unwrap();
        let out47 = dir.path().join("skeleton.glb");
        s3d_to_glb_model(&rig47, &out47, true, Some("SKE")).unwrap();
        let clips = glb_clips(&out47);
        eprintln!("global6_chr SKE clips: {clips:?}");

        let combat: Vec<&(String, usize)> =
            clips.iter().filter(|(n, _)| n.contains("combat")).collect();
        assert!(!combat.is_empty(),
            "SKE from global6_chr.s3d + globalske_chr2.s3d must yield a 'combat' clip \
             (the melee swing the renderer resolves for OP_Animation C05); got {clips:?}");

        // The supplement is keyed to this exact rig, so its clips must bind broadly — a clip that
        // animates a handful of bones would twitch one limb while the body held its bind pose.
        let richest = clips.iter().map(|(_, j)| *j).max().unwrap_or(0);
        for (name, joints) in &combat {
            assert!(*joints * 2 >= richest,
                "combat clip {name} animates only {joints} joints vs the model's richest clip's \
                 {richest} — the supplement bound to the wrong skeleton");
        }

        // CONTROL: the 25-bone rig has no combat animation in ANY archive; the supplement's bone
        // names match it 4/25, so the coverage guard must reject it rather than emit a broken clip.
        let out25 = dir.path().join("skeleton_25.glb");
        s3d_to_glb_model(&rig25, &out25, true, Some("SKE")).unwrap();
        let clips25 = glb_clips(&out25);
        eprintln!("global_chr SKE clips (control): {clips25:?}");
        assert!(clips25.iter().all(|(n, _)| !n.contains("combat")),
            "control: the 25-bone global_chr SKE must NOT gain a combat clip — the supplement \
             matches only 4/25 of its bones, so any clip here would be garbage; got {clips25:?}");
    }
}

#[cfg(test)]
mod eqg_tests;

#[cfg(test)]
mod cutout_tests;

#[cfg(test)]
mod vertex_alpha_tests;

#[cfg(test)]
mod prepared_static_legacy_tests {
    use super::*;
    #[test]
    fn legacy_material_overrides_and_metadata_remain_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.glb");
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let meshes = vec![MeshData {
            name: "legacy".into(),
            positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            normals: vec![[0., 0., 1.]; 3],
            uvs: vec![[0., 0.]; 3],
            primitives: vec![PrimitiveData {
                indices: vec![0, 1, 2],
                material_idx: 0,
                extras: None,
            }],
        }];
        let materials = vec![MaterialData {
            name: "legacy".into(),
            texture_idx: Some(0),
            base_color: [0.2, 0.4, 0.6, 0.1],
            alpha_mode: AlphaMode::Blend(600),
            anim: None,
        }];
        write_glb(
            &path,
            &meshes,
            &materials,
            &[TextureData {
                name: "pixel".into(),
                png_bytes: png.into_inner(),
            }],
        )
        .unwrap();
        let gltf = gltf::Gltf::open(path).unwrap();
        assert!(gltf.as_json().extras.is_none());
        assert_eq!(
            gltf.as_json().asset.generator.as_deref(),
            Some("s3d_to_gltf")
        );
        let material = gltf.materials().next().unwrap();
        assert_eq!(
            material.pbr_metallic_roughness().base_color_factor(),
            [1., 1., 1., 0.6]
        );
        assert_eq!(material.alpha_mode(), gltf::material::AlphaMode::Blend);
        assert!(material.double_sided());
        assert!(gltf
            .meshes()
            .next()
            .unwrap()
            .primitives()
            .next()
            .unwrap()
            .get(&gltf::Semantic::Colors(0))
            .is_none());
    }
}
