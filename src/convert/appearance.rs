//! Hair, beard and eye choices for player character models.

use super::*;

/// Name of the glTF mesh that contains every appearance choice.
pub(crate) const MESH_NAME: &str = "__appearance__";

/// Node scale of the appearance mesh. A client that predates appearance choices skips a skinned
/// mesh with a node scale other than the body's, and glTF ignores the value for skinning.
pub(crate) const NODE_SCALE: f32 = 0.5;

/// Highest eye color index plus one within a race's block of `CHR_EYE` textures.
const EYE_COLORS: u32 = 20;

/// One drawable choice with a vertex buffer of its own.
#[derive(Default)]
pub(crate) struct Part {
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) uvs: Vec<[f32; 2]>,
    pub(crate) joints: Vec<u16>,
    pub(crate) indices: Vec<u32>,
    pub(crate) material_idx: usize,
    pub(crate) extras: serde_json::Value,
}

/// Vertex buffers of the body mesh that an eye choice copies from.
pub(crate) struct Body<'a> {
    pub(crate) positions: &'a [[f32; 3]],
    pub(crate) normals: &'a [[f32; 3]],
    pub(crate) uvs: &'a [[f32; 2]],
    pub(crate) joints: &'a [u16],
}

/// The model's own eye triangles for one side, `"l"` or `"r"`.
pub(crate) struct Eye {
    pub(crate) side: &'static str,
    pub(crate) indices: Vec<u32>,
}

/// Returns the race id and gender (0 male, 1 female) for a player model code such as `HUM`, or
/// `None` for any other code.
pub(crate) fn player_race(code: &str) -> Option<(u32, u32)> {
    let code = code.to_ascii_uppercase();
    let (prefix, last) = code.split_at_checked(2)?;
    let race = match (prefix, last) {
        ("HU", "M" | "F") => 1,
        ("BA", "M" | "F") => 2,
        ("ER", "M" | "F") => 3,
        ("EL", "M" | "F") => 4,
        ("HI", "M" | "F") => 5,
        ("DA", "M" | "F") => 6,
        ("HA", "M" | "F") => 7,
        ("DW", "M" | "F") => 8,
        ("TR", "M" | "F") => 9,
        ("OG", "M" | "F") => 10,
        ("HO", "M" | "F") => 11,
        ("GN", "M" | "F") => 12,
        ("IK", "M" | "F") => 128,
        ("KE", "M" | "F") => 130,
        _ => return None,
    };
    Some((race, u32::from(last == "F")))
}

/// Returns the first item model number of the hair and beard models of `race`, or `None` for a
/// race with no block of numbers.
pub(crate) fn item_base(race: u32) -> Option<u32> {
    Some(match race {
        1 => 360, 2 => 540, 3 => 480, 4 => 240, 5 => 300, 6 => 180, 7 => 60, 8 => 120,
        9 => 660, 10 => 720, 11 => 780, 12 => 0, 128 => 420, 130 => 600,
        _ => return None,
    })
}

/// Returns the offset of the block of `CHR_EYE` textures for `race`.
fn eye_offset(race: u32) -> u32 {
    match race {
        6 => 20,
        128 => 40,
        130 => 60,
        10 => 80,
        9 => 100,
        _ => 0,
    }
}

/// An open archive beside the character archive, with its WLD documents.
struct Library {
    pfs: libeq_pfs::PfsReader<fs::File>,
    wlds: Vec<Vec<u8>>,
}

fn open_library(input: &Path, name: &str) -> Result<Option<Library>> {
    let path = input.with_file_name(name);
    let file = match fs::File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("open {}", path.display())),
    };
    let mut pfs = libeq_pfs::PfsReader::open(file)
        .with_context(|| format!("parse PFS {}", path.display()))?;
    let mut wlds = Vec::new();
    for wld in pfs.filenames()?.iter().filter(|f| f.to_lowercase().ends_with(".wld")) {
        if let Some(bytes) = pfs.get(wld)? {
            wlds.push(bytes);
        }
    }
    Ok(Some(Library { pfs, wlds }))
}

/// Collects the hair models, beard models and eye colors of the player model `code`.
///
/// Returns an empty list for a code that names no player model.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect(
    input: &Path,
    code: &str,
    skel: &Skel,
    body: &Body,
    eyes: &[Eye],
    layers: &[Layer],
    materials: &mut Vec<MaterialData>,
    textures: &mut Vec<TextureData>,
    texture_map: &mut HashMap<String, usize>,
) -> Result<Vec<Part>> {
    let Some((race, gender)) = player_race(code) else { return Ok(Vec::new()) };
    let mut libraries = Vec::new();
    for name in ["lgequip.s3d", "lgequip2.s3d"] {
        match open_library(input, name)? {
            Some(library) => libraries.push(library),
            None => eprintln!("  warning: no {name} beside {}, skipping its choices", input.display()),
        }
    }
    // item models are placed at the origin of the head bone
    let head_track = format!("{}HEHEAD_TRACK", code.to_ascii_uppercase());
    let head = skel.base_track.iter().position(|t| t.eq_ignore_ascii_case(&head_track));

    let mut parts = Vec::new();
    if let (Some(base), Some(head)) = (item_base(race), head) {
        let place = Mat4::from_translation(skel.world[head].w_axis.truncate());
        // parse each equipment WLD once for every style lookup
        let mut parsed = Vec::new();
        for library in &mut libraries {
            let mut docs = Vec::new();
            for bytes in &library.wlds {
                let doc = WldDoc::parse(bytes).map_err(|e| anyhow::anyhow!("{e:?}"))?;
                docs.push((doc, bytes.as_slice()));
            }
            parsed.push((&mut library.pfs, docs));
        }
        for (kind, first) in [("hair_model", 1000), ("beard_model", 2000)] {
            let block = first + base + 30 * gender;
            for style in 0..30u32 {
                let actor = format!("IT{}_", block + style);
                for (pfs, docs) in &mut parsed {
                    let extras = serde_json::json!({
                        "eq_head_part": kind, "eq_style": style, "eq_default_hidden": true,
                    });
                    let found = item_parts(
                        pfs, docs, &actor, place, head as u16, &extras,
                        materials, textures, texture_map,
                    )?;
                    if !found.is_empty() {
                        parts.extend(found);
                        break;
                    }
                }
            }
        }
    }

    for layer in layers {
        let extras = serde_json::json!({
            "eq_head_part": "detail", "eq_detail": layer.detail, "eq_default_hidden": true,
        });
        parts.push(copy_of(body, &layer.indices, layer.material_idx, extras, false));
    }

    for eye in eyes {
        for color in 1..EYE_COLORS {
            let name = format!("chr_eye{:03}", eye_offset(race) + color);
            for library in &mut libraries {
                let Some(texture) = load_or_cache_texture(
                    &mut library.pfs, &name, AlphaMode::Opaque, textures, texture_map,
                )? else {
                    continue;
                };
                let upright = crate::zone::texture_decodes_upright(
                    std::slice::from_mut(&mut library.pfs), &name,
                ) == Some(true);
                let material_idx = materials.len();
                materials.push(MaterialData {
                    name: name.clone(),
                    texture_idx: Some(texture),
                    base_color: [1.0; 4],
                    alpha_mode: AlphaMode::Opaque,
                    anim: None,
                });
                let extras = serde_json::json!({
                    "eq_eye": eye.side, "eq_color": color, "eq_default_hidden": true,
                });
                parts.push(copy_of(body, &eye.indices, material_idx, extras, upright));
                break;
            }
        }
    }
    Ok(parts)
}

/// An overlay texture of a face detail on one head primitive.
pub(crate) struct Layer {
    pub detail: u8,
    pub material_idx: usize,
    pub indices: Vec<u32>,
}

/// Returns the overlay of each face detail for the head primitive with the material
/// `material_name` and the triangles `indices`.
///
/// The material of a detail has a texture with the suffix `_layer`. A material without one
/// gives no overlay.
pub(crate) fn layers(
    wld: &libeq_wld::Wld,
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
    material_name: &str,
    indices: &[u32],
    materials: &mut Vec<MaterialData>,
    textures: &mut Vec<TextureData>,
    texture_map: &mut HashMap<String, usize>,
) -> Result<Vec<Layer>> {
    let mut layers = Vec::new();
    // a head material is named {CODE}HE{detail}{face}{piece}_MDF
    let Some((prefix, piece)) = material_name.split_once("HE000") else { return Ok(layers) };
    for detail in 1..=9u8 {
        let name = format!("{prefix}HE{detail:02}0{piece}");
        let Some(source) = wld.materials()
            .find(|m| m.name() == Some(name.as_str()))
            .and_then(|m| {
                let texture = m.base_color_texture()?;
                let layer = texture.iter_sources()
                    .find_map(|s| s.strip_suffix("_layer").map(str::to_owned));
                layer
            })
        else {
            continue;
        };
        let alpha_mode = AlphaMode::Blend(1000);
        let texture = load_or_cache_texture(pfs, &source, alpha_mode, textures, texture_map)?
            .with_context(|| format!("material {name} has no texture {source}"))?;
        materials.push(MaterialData {
            name: source,
            texture_idx: Some(texture),
            base_color: [1.0; 4],
            alpha_mode,
            anim: None,
        });
        layers.push(Layer { detail, material_idx: materials.len() - 1, indices: indices.to_vec() });
    }
    Ok(layers)
}

/// Copies the triangles at `indices` out of `body` into a [`Part`], flipping V if `flip_v`.
fn copy_of(body: &Body, indices: &[u32], material_idx: usize, extras: serde_json::Value, flip_v: bool) -> Part {
    let mut part = Part { material_idx, extras, ..Part::default() };
    let mut moved: HashMap<u32, u32> = HashMap::new();
    for &index in indices {
        let new = *moved.entry(index).or_insert_with(|| {
            let i = index as usize;
            let [u, v] = body.uvs[i];
            part.positions.push(body.positions[i]);
            part.normals.push(body.normals[i]);
            part.uvs.push([u, if flip_v { 1.0 - v } else { v }]);
            part.joints.push(body.joints[i]);
            (part.positions.len() - 1) as u32
        });
        part.indices.push(new);
    }
    part
}

/// Returns the meshes of the item model named by the prefix `actor`, posed by the bones of the
/// item model, moved by `place` into the bind pose of the character and bound to `joint`, or an
/// empty list if `docs` has no such model. Textures come from `pfs`.
/// Returns `true` if the mesh `name` belongs to the item model `actor`, as in `IT1300_`.
///
/// The mesh of an actor may carry a suffix between the item number and `_DMSPRITEDEF`.
fn is_item_mesh(name: &str, actor: &str) -> bool {
    name.strip_prefix(actor.trim_end_matches('_'))
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()) && rest.ends_with("_DMSPRITEDEF"))
}

/// Returns the root rotation to add to an item model, with `points` in head space where y is the
/// side axis and z is the up axis.
///
/// A hair or beard model mirrors from side to side. A model that mirrors along the up axis
/// instead lacks the root rotation that the other item models carry. Any other model gets no
/// turn.
fn root_turn(points: &[Vec3]) -> Mat4 {
    let (lo, hi) = points.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let middle = (lo + hi) / 2.0;
    if middle.y.abs() > 0.1 && middle.z.abs() < 0.05 {
        Mat4::from_quat(Quat::from_xyzw(-0.5, -0.5, -0.5, 0.5))
    } else {
        Mat4::IDENTITY
    }
}

#[allow(clippy::too_many_arguments)]
fn item_parts(
    pfs: &mut libeq_pfs::PfsReader<fs::File>,
    docs: &[(WldDoc, &[u8])],
    actor: &str,
    place: Mat4,
    joint: u16,
    extras: &serde_json::Value,
    materials: &mut Vec<MaterialData>,
    textures: &mut Vec<TextureData>,
    texture_map: &mut HashMap<String, usize>,
) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    for (doc, bytes) in docs {
        let Some((frag, mesh_name)) = doc.fragment_iter::<DmSpriteDef2>().find_map(|f| {
            let name = doc.get_string(f.name_reference)?;
            is_item_mesh(name, actor).then_some((f, name))
        }) else {
            continue;
        };
        // each run of vertices is stored in the frame of one bone of the item model
        let item = build_skel(doc, Some(actor))
            .with_context(|| format!("item model {actor} has no skeleton"))?;
        let mut bones = Vec::with_capacity(frag.positions.len());
        for &(count, bone) in &frag.skin_assignment_groups {
            let world = item.world.get(bone as usize)
                .with_context(|| format!("item model {actor} has no bone {bone}"))?;
            bones.extend(std::iter::repeat_n(*world, count as usize));
        }
        anyhow::ensure!(bones.len() == frag.positions.len(), "item model {actor} leaves vertices without a bone");
        let scale = 1.0 / ((1u32 << frag.scale) as f32);
        let center = Vec3::new(frag.center.0, frag.center.1, frag.center.2);
        let points: Vec<Vec3> = frag.positions.iter().zip(&bones)
            .map(|(p, bone)| bone.transform_point3(center + Vec3::new(p.0 as f32, p.1 as f32, p.2 as f32) * scale))
            .collect();
        let turn = root_turn(&points);
        let positions: Vec<[f32; 3]> = points.iter()
            .map(|&p| (place * turn).transform_point3(p).to_array())
            .collect();
        let normals: Vec<[f32; 3]> = frag.vertex_normals.iter().zip(&bones)
            .map(|(n, bone)| (turn * *bone).transform_vector3(Vec3::new(n.0 as f32, n.1 as f32, n.2 as f32) / 127.0).normalize_or_zero().to_array())
            .collect();

        let wld = libeq_wld::load(bytes).map_err(|e| anyhow::anyhow!("{e}"))?;
        let Some(mesh) = wld.meshes().find(|m| m.name() == Some(mesh_name)) else { continue };
        let uvs = mesh.texture_coordinates();
        for primitive in mesh.primitives() {
            let indices = primitive.indices();
            if indices.is_empty() || indices.iter().any(|&i| i as usize >= positions.len()) {
                continue;
            }
            let material = primitive.material();
            let source = material.base_color_texture().and_then(|t| t.source());
            let material_idx = get_or_create_material(
                materials, texture_map, textures, &material, source.as_deref(), pfs,
            )?;
            let upright = source.as_deref().is_some_and(|name| {
                crate::zone::texture_decodes_upright(std::slice::from_mut(pfs), name)
                    == Some(true)
            });
            let body = Body {
                positions: &positions,
                normals: &(0..positions.len())
                    .map(|i| normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]))
                    .collect::<Vec<_>>(),
                uvs: &(0..positions.len())
                    .map(|i| uvs.get(i).copied().unwrap_or([0.0, 0.0]))
                    .collect::<Vec<_>>(),
                joints: &vec![joint; positions.len()],
            };
            parts.push(copy_of(&body, &indices, material_idx, extras.clone(), upright));
        }
        break;
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    #[test]
    fn item_mesh_name_may_carry_a_suffix() {
        assert!(is_item_mesh("IT1300_DMSPRITEDEF", "IT1300_"));
        assert!(is_item_mesh("IT1302IT01_DMSPRITEDEF", "IT1302_"));
        assert!(!is_item_mesh("IT13020_DMSPRITEDEF", "IT1302_"));
        assert!(!is_item_mesh("IT1302_ACTORDEF", "IT1302_"));
    }

    #[test]
    fn root_turn_stands_up_a_model_without_a_root_rotation() {
        // mirrored along z and offset along y, the shape of a gnome beard
        let lying = [Vec3::new(0.0, 0.2, -0.3), Vec3::new(0.4, 0.9, 0.3)];
        let turned: Vec<Vec3> = lying.iter().map(|&p| root_turn(&lying).transform_point3(p)).collect();
        assert!((turned[0] - Vec3::new(0.2, -0.3, 0.0)).length() < 1e-5, "{turned:?}");
        assert!((turned[1] - Vec3::new(0.9, 0.3, 0.4)).length() < 1e-5, "{turned:?}");

        let upright = [Vec3::new(0.0, -0.3, -0.1), Vec3::new(0.5, 0.3, 0.4)];
        assert_eq!(root_turn(&upright), Mat4::IDENTITY);
        // offset along both axes, so no mirror axis
        let lopsided = [Vec3::new(0.0, 0.2, 0.2), Vec3::new(0.5, 0.8, 0.8)];
        assert_eq!(root_turn(&lopsided), Mat4::IDENTITY);
    }

    #[test]
    fn player_race_reads_the_model_code() {
        assert_eq!(player_race("hum"), Some((1, 0)));
        assert_eq!(player_race("DWF"), Some((8, 1)));
        assert_eq!(player_race("elf"), Some((4, 1)));
        assert_eq!(player_race("bea"), None);
        assert_eq!(item_base(1), Some(360));
        assert_eq!(item_base(130), Some(600));
    }

    /// Bakes `globalhum_chr.s3d` and returns the GLB JSON.
    fn human_male() -> (Value, Vec<u8>) {
        bake("hum")
    }

    /// Bakes `global{code}_chr.s3d` and returns the GLB JSON and binary chunk.
    fn bake(code: &str) -> (Value, Vec<u8>) {
        let home = std::env::var("HOME").unwrap();
        let input = PathBuf::from(format!("{home}/eq_assets/everquest_rof2/global{code}_chr.s3d"));
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("race.glb");
        convert_s3d_to_glb_skinned(&input, &out, None).unwrap();
        let bytes = fs::read(&out).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        (serde_json::from_slice(&bytes[20..20 + len]).unwrap(), bytes[28 + len..].to_vec())
    }

    fn appearance_prims(doc: &Value) -> &Vec<Value> {
        assert_eq!(doc["meshes"][1]["name"], MESH_NAME);
        doc["meshes"][1]["primitives"].as_array().unwrap()
    }

    fn texture_of(doc: &Value, prim: &Value) -> u64 {
        let material = prim["material"].as_u64().unwrap() as usize;
        doc["materials"][material]["pbrMetallicRoughness"]["baseColorTexture"]["index"]
            .as_u64()
            .unwrap()
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn human_male_has_three_hair_styles_and_five_beards() {
        let doc = human_male().0;
        let mut styles: BTreeMap<String, BTreeSet<u64>> = BTreeMap::new();
        for prim in appearance_prims(&doc) {
            if let Some(part) = prim["extras"]["eq_head_part"].as_str() {
                styles.entry(part.to_string()).or_default().insert(prim["extras"]["eq_style"].as_u64().unwrap());
            }
        }
        assert_eq!(styles["hair_model"], BTreeSet::from([0, 1, 2]));
        assert_eq!(styles["beard_model"], BTreeSet::from([0, 1, 2, 3, 4]));
    }

    /// A released client skips a mesh with a node scale other than the body's.
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn appearance_mesh_stays_out_of_released_clients() {
        let doc = human_male().0;
        let node = doc["nodes"].as_array().unwrap().iter()
            .find(|n| n["name"] == MESH_NAME)
            .expect("appearance node");
        assert_eq!(node["scale"], serde_json::json!([0.5, 0.5, 0.5]));
        assert_eq!(node["mesh"], 1);
        assert_eq!(node["skin"], 0);
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn human_male_has_a_texture_for_each_eye_color_and_side() {
        let doc = human_male().0;
        for side in ["l", "r"] {
            let own: Vec<&Value> = doc["meshes"][0]["primitives"].as_array().unwrap().iter()
                .filter(|p| p["extras"]["eq_eye"] == side)
                .collect();
            assert_eq!(own.len(), 1, "the model's own {side} eye");
            assert_eq!(own[0]["extras"]["eq_color"], 0);
            let colors: BTreeMap<u64, u64> = appearance_prims(&doc).iter()
                .filter(|p| p["extras"]["eq_eye"] == side)
                .map(|p| (p["extras"]["eq_color"].as_u64().unwrap(), texture_of(&doc, p)))
                .collect();
            assert_eq!(colors.keys().copied().collect::<Vec<_>>(), (1..=10).collect::<Vec<_>>());
            assert_eq!(colors.values().collect::<BTreeSet<_>>().len(), 10, "distinct textures");
        }
    }

    /// Returns the mean position of each mesh of `kind`, in the y-up frame of the GLB.
    fn centres(glb: &(Value, Vec<u8>), kind: &str) -> Vec<[f32; 3]> {
        let (doc, bin) = glb;
        appearance_prims(doc).iter()
            .filter(|p| p["extras"]["eq_head_part"] == kind)
            .map(|prim| {
                let accessor = &doc["accessors"][prim["attributes"]["POSITION"].as_u64().unwrap() as usize];
                let view = &doc["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
                let start = view["byteOffset"].as_u64().unwrap_or(0) as usize;
                let count = accessor["count"].as_u64().unwrap() as usize;
                let mut sum = [0.0f32; 3];
                for (i, chunk) in bin[start..start + count * 12].as_chunks::<4>().0.iter().enumerate() {
                    sum[i % 3] += f32::from_le_bytes(*chunk) / count as f32;
                }
                sum
            })
            .collect()
    }

    /// The human male head spans x -0.33 to 0.37 (forward), y 2.31 to 3.13 (up) and z -0.28 to
    /// 0.28 (side).
    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn hair_and_beards_sit_on_the_head() {
        let glb = human_male();
        for [x, y, z] in centres(&glb, "beard_model") {
            assert!((0.0..0.4).contains(&x) && (2.2..2.7).contains(&y) && z.abs() < 0.2,
                "beard mesh at {x} {y} {z}");
        }
        for [x, y, z] in centres(&glb, "hair_model") {
            assert!((-0.4..0.4).contains(&x) && (2.2..3.0).contains(&y) && z.abs() < 0.3,
                "hair mesh at {x} {y} {z}");
        }
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn gnome_and_halfling_beards_are_on_the_chin() {
        for code in ["gnm", "hom"] {
            let beards = centres(&bake(code), "beard_model");
            assert!(!beards.is_empty(), "{code} has no beard meshes");
            for [x, y, z] in beards {
                // on the face side of the head, below the eyes
                assert!(z.abs() < 0.1 && x > -0.1 && y < 3.15, "{code} beard mesh at {x} {y} {z}");
            }
        }
    }

    /// Returns the detail numbers of the overlays of a GLB.
    fn details(doc: &Value) -> BTreeSet<u64> {
        appearance_prims(doc).iter()
            .filter(|p| p["extras"]["eq_head_part"] == "detail")
            .map(|p| p["extras"]["eq_detail"].as_u64().unwrap())
            .collect()
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn each_race_has_an_overlay_for_each_of_its_details() {
        for (code, last) in [("baf", 8), ("bam", 8), ("erf", 8), ("erm", 5), ("dwf", 1), ("him", 3)] {
            assert_eq!(details(&bake(code).0), (1..=last).collect(), "{code}");
        }
        assert_eq!(details(&bake("elm").0), BTreeSet::new(), "wood elf male");
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn detail_overlays_blend_over_the_head() {
        let doc = bake("dwf").0;
        let overlays: Vec<&Value> = appearance_prims(&doc).iter()
            .filter(|p| p["extras"]["eq_head_part"] == "detail")
            .collect();
        // head pieces 1 and 3
        assert_eq!(overlays.len(), 2);
        for prim in overlays {
            assert_eq!(prim["extras"]["eq_default_hidden"], true);
            let material = prim["material"].as_u64().unwrap() as usize;
            assert_eq!(doc["materials"][material]["alphaMode"], "BLEND");
        }
    }
}
