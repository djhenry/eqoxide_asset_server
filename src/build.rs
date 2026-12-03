use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::cas::Cas;
use crate::convert::s3d_to_glb_model;
use crate::manifest::{Manifest, ManifestStore};
use crate::zone::bake_zone;

/// The `common` model set: (source archive, model code, output `.glb`). A `None`
/// model code converts the whole archive (one model per `global*_chr.s3d`); a
/// `Some("XXX")` extracts that single 3-char EQ model out of a multi-model archive.
/// Reproducible from raw EQ files alone (no curated/hand-built artifacts) — other
/// EQEmu operators get the same set from their own client install. An archive that is
/// genuinely absent is skipped with a warning and a model that fails to convert is
/// non-fatal, but an archive that is present-but-unreadable, a bake that converts nothing,
/// and a bake that yields no `common` files are all fatal (#45).
///
/// Two groups:
///  1. The client's render archetypes (`humanoid`, `elf`, … — the names
///     `models::archetype_to_chr_s3d` loads). These must keep their exact names +
///     source archives so the client renders unchanged.
///  2. Every playable race+gender as `race_<archivecode>.glb` (the widest base-race
///     set, for the client to map spawns onto). Named by raw archive code rather
///     than race name to avoid mislabeling (EQ's `hom`/`ham` half-elf/halfling
///     codes are easy to swap).
pub(crate) const COMMON_MODELS: &[(&str, Option<&str>, &str)] = &[
    // --- client render archetypes (match models::archetype_to_chr_s3d) ---
    ("globalhum_chr.s3d",     None,        "humanoid.glb"),  // human male
    ("globalelf_chr.s3d",     None,        "elf.glb"),       // wood elf
    ("globaldwf_chr.s3d",     None,        "dwarf.glb"),     // dwarf
    ("blackburrow_chr.s3d",   Some("GNN"), "gnoll.glb"),     // gnoll (GNN model; GNM/GNF are gnome)
    ("globalfroglok_chr.s3d", None,        "frog.glb"),      // froglok
    // Skeleton: the 47-bone SKE (`SKE_HS_DEF`) in global6_chr.s3d, NOT the 25-bone SKE in
    // global_chr.s3d. Only the 47-bone rig has combat animation — its melee/hit/spell clips ship
    // in the animation-only supplement `globalske_chr2.s3d`, whose bone tracks match the 47-bone
    // rig 46/47 and the 25-bone rig 4/25. No archive anywhere carries C-family (combat) tracks for
    // the 25-bone rig, so baking that one can never produce a swing (eqoxide#704).
    ("global6_chr.s3d",       Some("SKE"), "skeleton.glb"),
    ("befallen_chr.s3d",      Some("ZOM"), "zombie.glb"),
    ("acrylia_chr.s3d",       Some("SPI"), "creature.glb"),  // spider
    ("global2_chr.s3d",       Some("BEA"), "bear.glb"),
    ("global6_chr.s3d",       Some("WOL"), "wolf.glb"),
    ("akanon_chr.s3d",        Some("RAT"), "rat.glb"),
    ("acrylia_chr.s3d",       Some("SNA"), "snake.glb"),
    ("befallen_chr.s3d",      Some("BAT"), "bat.glb"),
    ("airplane_chr.s3d",      Some("WAS"), "wasp.glb"),
    ("burningwood_chr.s3d",   Some("WUR"), "worm.glb"),      // wurm (serpentine)
    ("airplane_chr.s3d",      Some("AVI"), "bird.glb"),      // aviak
    // --- playable races with a standalone model in their own archive, both genders ---
    // Every playable race+gender has its own `global<code>_chr.s3d` skeletal model in
    // the Titanium client (the client loads a distinct archive per race; there is no
    // model sharing). The client maps each race to its own model with no fallback.
    ("globalhum_chr.s3d",     None, "race_hum.glb"), ("globalhuf_chr.s3d", None, "race_huf.glb"),
    ("globalbam_chr.s3d",     None, "race_bam.glb"), ("globalbaf_chr.s3d", None, "race_baf.glb"),
    ("globalelm_chr.s3d",     None, "race_elm.glb"), ("globalelf_chr.s3d", None, "race_elf.glb"),
    ("globalhom_chr.s3d",     None, "race_hom.glb"), ("globalhof_chr.s3d", None, "race_hof.glb"),
    ("globaldwm_chr.s3d",     None, "race_dwm.glb"), ("globaldwf_chr.s3d", None, "race_dwf.glb"),
    ("globalgnm_chr.s3d",     None, "race_gnm.glb"), ("globalgnf_chr.s3d", None, "race_gnf.glb"),
    ("globalikm_chr.s3d",     None, "race_ikm.glb"), ("globalikf_chr.s3d", None, "race_ikf.glb"),
    ("globalkem_chr.s3d",     None, "race_kem.glb"), ("globalkef_chr.s3d", None, "race_kef.glb"),
    ("globalogm_chr.s3d",     None, "race_ogm.glb"), ("globalogf_chr.s3d", None, "race_ogf.glb"),
    ("globaltrm_chr.s3d",     None, "race_trm.glb"), ("globaltrf_chr.s3d", None, "race_trf.glb"),
    ("globalerm_chr.s3d",     None, "race_erm.glb"), ("globalerf_chr.s3d", None, "race_erf.glb"),
    ("globalhim_chr.s3d",     None, "race_him.glb"), ("globalhif_chr.s3d", None, "race_hif.glb"),
    ("globaldam_chr.s3d",     None, "race_dam.glb"), ("globaldaf_chr.s3d", None, "race_daf.glb"),
    ("globalham_chr.s3d",     None, "race_ham.glb"), ("globalhaf_chr.s3d", None, "race_haf.glb"),
    ("globalpcfroglok_chr.s3d", None, "race_pcfroglok.glb"),
    // Boat/ship NPC models are EQG archives (not S3D) — the bake routes `.eqg` to the EQG converter.
    ("row.eqg", None, "boat.glb"),   // Rowboat (race 502) → the small boat mesh (#194)
    ("shi.eqg", None, "ship.glb"),   // Ship/Launch/ferries (races 72/73/141/…) → the large ship hull (#194)
];

/// Resolve the worker-thread count for a build. An explicit `--jobs N` (already
/// validated `>= 1` by clap) is used as-is; otherwise default to all-but-one core,
/// floored at 1, falling back to 1 if the core count can't be determined.
pub fn resolve_jobs(requested: Option<usize>) -> usize {
    match requested {
        Some(n) => n,
        None => std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1))
            .unwrap_or(1)
            .max(1),
    }
}

/// What happened to one `COMMON_MODELS` entry during a bake. Distinguishing these is the
/// whole point of #45: "the operator doesn't have this archive" and "this archive is there
/// but we couldn't read it" used to be the same code path.
enum ModelOutcome {
    /// THIS run wrote the `.glb`. Only these are safe to ingest.
    Converted,
    /// The archive is genuinely absent. Legitimate and non-fatal: operators may hold a
    /// partial client install.
    Absent,
    /// The archive is present but unreadable (permissions, SELinux label, IO error).
    /// Never a legitimate skip — an archive we name is one we expect to read.
    Unreadable(String),
    /// The archive was read but conversion failed or panicked. Non-fatal, as before.
    Failed,
}

/// Outcome counts for a `build_from_raw`, so the caller can print a summary that makes
/// "converted 0 of 47" visible on stdout without setting `RUST_LOG`.
pub struct RawBuildReport {
    pub manifests: Vec<Manifest>,
    pub converted: usize,
    pub absent: usize,
    pub failed: usize,
    pub expected: usize,
}

pub fn build_from_raw(
    cas: &Cas,
    store: &ManifestStore,
    raw_dir: &Path,
    work_dir: &Path,
    pool: &rayon::ThreadPool,
) -> anyhow::Result<RawBuildReport> {
    let common_out = work_dir.join("common");
    std::fs::create_dir_all(&common_out)?;
    let outcomes: Vec<(&str, ModelOutcome)> = pool.install(|| {
        COMMON_MODELS.par_iter().map(|(archive, model_code, out_name)| {
            let src = raw_dir.join(archive);
            // Probe with an actual open rather than `Path::exists()`, which collapses every
            // stat error into `false` and so made an unreadable archive look exactly like one
            // the operator simply doesn't have (#45). `fs::metadata` is not enough either: it
            // succeeds on a mode-000 file, so only an open proves the bytes are reachable.
            if let Err(e) = std::fs::File::open(&src) {
                return match e.kind() {
                    std::io::ErrorKind::NotFound => {
                        tracing::warn!("skip missing archive {archive} (for {out_name})");
                        (*out_name, ModelOutcome::Absent)
                    }
                    _ => {
                        tracing::error!("cannot read archive {archive} (for {out_name}): {e}");
                        (*out_name, ModelOutcome::Unreadable(format!("{archive}: {e}")))
                    }
                };
            }
            // Per-model conversion can panic on malformed archives; isolate each so one
            // bad model doesn't abort the whole common build.
            let out = common_out.join(out_name);
            // EQG boat/ship archives (row.eqg, shi.eqg) use the EQGM `.mod` mesh format, not WLD.
            let result = std::panic::catch_unwind(|| {
                if archive.to_ascii_lowercase().ends_with(".eqg") {
                    crate::convert::eqg_to_glb_model(&src, &out)
                } else {
                    s3d_to_glb_model(&src, &out, true, *model_code)
                }
            });
            match result {
                Ok(Ok(())) => (*out_name, ModelOutcome::Converted),
                Ok(Err(e)) => {
                    tracing::warn!("skip model {out_name} from {archive}: {}", short_err(&e));
                    (*out_name, ModelOutcome::Failed)
                }
                Err(_) => {
                    tracing::warn!("skip model {out_name} from {archive}: conversion panicked");
                    (*out_name, ModelOutcome::Failed)
                }
            }
        }).collect()
    });

    // An archive we expect but cannot read is a broken environment, not a partial install.
    // In the incident the whole raw tree was labelled `user_home_t` and every one of 4253
    // archives read as "missing", so the bake happily published a degraded set.
    let unreadable: Vec<&str> = outcomes.iter()
        .filter_map(|(_, o)| match o { ModelOutcome::Unreadable(m) => Some(m.as_str()), _ => None })
        .collect();
    if !unreadable.is_empty() {
        anyhow::bail!(
            "{} expected archive(s) could not be read — refusing to publish a degraded \
             bake. Each open failed with something other than 'not found', so the files or \
             the directory holding them are unreachable rather than absent. Check \
             permissions/SELinux labels on {}:\n  {}",
            unreadable.len(), raw_dir.display(), unreadable.join("\n  "),
        );
    }

    // Ingest only what THIS run produced. The work dir is never cleaned between bakes, so
    // globbing it republishes an earlier run's artifacts as if freshly built (#45).
    let converted: std::collections::HashSet<&str> = outcomes.iter()
        .filter(|(_, o)| matches!(o, ModelOutcome::Converted))
        .map(|(n, _)| *n)
        .collect();
    let absent = outcomes.iter().filter(|(_, o)| matches!(o, ModelOutcome::Absent)).count();
    let failed = outcomes.iter().filter(|(_, o)| matches!(o, ModelOutcome::Failed)).count();

    // Converting nothing at all is never a real bake: --raw is pointing somewhere wrong.
    // Without this, a fresh store publishes an empty `common` and exits 0, because every
    // archive looked legitimately absent and there was no previous manifest to shrink from.
    if converted.is_empty() {
        anyhow::bail!(
            "converted 0 of {} expected models from {} — refusing to publish. \
             Is --raw pointing at an EQ client install, and is it readable?",
            COMMON_MODELS.len(), raw_dir.display(),
        );
    }
    // The check above counts all of COMMON_MODELS, but the 29 `race_*` entries publish to
    // their own `charmodel/*` sets — so one converted race archive satisfies it while
    // `common` itself gets nothing, and an empty `common` is republished with `latest`
    // repointed at it. That is precisely the symptom #45 reports, so gate on it separately.
    // Checked here, before the loop below publishes anything, so a doomed bake does not
    // leave half its `charmodel/*` sets updated.
    if !converted.iter().any(|n| !n.starts_with("race_")) {
        anyhow::bail!(
            "converted {} model(s) from {} but none of them belong to the 'common' set — \
             refusing to publish it empty. Are the archetype archives (global*_chr.s3d and \
             the zone character archives) present and readable?",
            converted.len(), raw_dir.display(),
        );
    }

    // Split the character models into two tiers so the client no longer downloads all ~457 MB up
    // front (eqoxide#224):
    //   • The small monster/generic ARCHETYPES stay in `common` — synced once at startup and used
    //     everywhere (NPC fallbacks).
    //   • Each big playable-race model (`race_*.glb`, ~15 MB) becomes its own `charmodel/<key>` set
    //     the client syncs ON DEMAND the first time a spawn of that race appears. Only the races
    //     actually present in a session are ever downloaded.
    // The CAS is content-addressed, so splitting into more manifests shares chunks — no extra bytes
    // stored, just finer-grained fetch units.
    let mut common_files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut manifests = Vec::new();
    for (_, _, out_name) in COMMON_MODELS {
        // Not `p.exists()`: a leftover GLB from an earlier bake also exists.
        if !converted.contains(out_name) { continue; }
        let p = common_out.join(out_name);
        let bytes = std::fs::read(&p)?;
        if out_name.starts_with("race_") {
            // per-race on-demand set, named by the client's model key (the file basename, e.g.
            // "race_hum" → set "charmodel/race_hum").
            let key = out_name.strip_suffix(".glb").unwrap_or(out_name);
            let m = store.build_and_write(cas, &format!("charmodel/{key}"), &[(out_name.to_string(), bytes)], crate::compatibility::ReaderRequirements::legacy())?;
            manifests.push(m);
        } else {
            common_files.push((out_name.to_string(), bytes));
        }
    }
    let common = store.build_and_write(cas, "common", &common_files, crate::compatibility::ReaderRequirements::legacy())?;
    manifests.push(common);
    Ok(RawBuildReport {
        manifests,
        converted: converted.len(),
        absent,
        failed,
        expected: COMMON_MODELS.len(),
    })
}

/// True for archives that hold zone terrain (`<short>.s3d`), excluding the
/// character/object/armor companion archives (`_chr`, `_obj`, `_amr`, with any
/// trailing digits like `_chr2`/`_obj2`) and the global/equipment/sky archives.
fn is_zone_archive(name: &str) -> bool {
    let n = name.to_lowercase();
    let Some(stem) = n.strip_suffix(".s3d") else { return false };
    if stem.starts_with("global") || stem.starts_with("gequip") || stem == "sky" {
        return false;
    }
    // Non-terrain archives that sit in the client install: loading-screen bitmaps (bmpwad*),
    // per-zone lighting (`*_lit`), and the shared grass texture archive.
    if stem.starts_with("bmpwad") || stem.ends_with("_lit") || stem == "grass" {
        return false;
    }
    // Reject companion archives: a `_chr`/`_obj`/`_amr` tag followed only by digits.
    for tag in ["_chr", "_obj", "_amr"] {
        if let Some(pos) = stem.rfind(tag) {
            let rest = &stem[pos + tag.len()..];
            if rest.is_empty() || rest.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
        }
    }
    true
}

/// Trim a (possibly multi-megabyte) libeq error to a single readable line — its
/// Debug output embeds raw fragment bytes that otherwise flood the log.
fn short_err(e: &impl std::fmt::Display) -> String {
    let mut s = e.to_string();
    if let Some(nl) = s.find('\n') { s.truncate(nl); }
    if s.len() > 200 { s.truncate(200); s.push('…'); }
    s
}

/// Build the "zonedoors/<short>" set: the zone's object archive (`<short>_obj.s3d`) so the client
/// renders clickable-door 3D models from the asset-server cache instead of ~/eq_assets. Door object
/// models live in `_obj.s3d`; the client's load_object_models skips the main `.s3d` if it's absent,
/// so we don't ship the (large, GLB-redundant) terrain archive. Returns None if the zone has no obj.
pub fn build_zonedoors_from_raw(cas: &Cas, store: &ManifestStore, raw_dir: &Path, short: &str)
    -> anyhow::Result<Option<Manifest>>
{
    let obj = raw_dir.join(format!("{short}_obj.s3d"));
    if !obj.exists() { return Ok(None); }
    let tmp = std::env::temp_dir().join(format!("{short}_doors.glb"));
    let wrote = crate::zone::bake_object_models_glb(&obj, &tmp)?;
    if !wrote { return Ok(None); }
    let bytes = std::fs::read(&tmp)?;
    let _ = std::fs::remove_file(&tmp);
    let files = vec![(format!("{short}_doors.glb"), bytes)];
    Ok(Some(store.build_and_write(cas, &format!("zonedoors/{short}"), &files, crate::compatibility::ReaderRequirements::legacy())?))
}

pub fn build_zones_from_raw(
    cas: &Cas,
    store: &ManifestStore,
    raw_dir: &Path,
    work_dir: &Path,
    pool: &rayon::ThreadPool,
) -> anyhow::Result<Vec<String>> {
    // Inventory reports EQG support gaps without feeding those sources to WLD bakers.
    let inventory = crate::zone_source::inventory_zones(raw_dir)?;
    if inventory.archives_scanned > 0 || !inventory.orphan_descriptors.is_empty() || !inventory.errors.is_empty() {
        tracing::warn!("{}", inventory.summary());
        for error in &inventory.errors {
            tracing::warn!("EQG inventory {}: {}", error.resource, error.message);
        }
    }
    // libeq panics (not Errs) on some malformed WLDs; we catch_unwind each zone and
    // log a clean WARN, so silence the default hook's verbose backtrace dump. Set once
    // before the parallel region (the hook is process-global).
    std::panic::set_hook(Box::new(|_| {}));

    // Collect zone archive paths first, then fan out the per-zone conversion.
    let mut zone_paths = Vec::new();
    for entry in std::fs::read_dir(raw_dir)? {
        let path = entry?.path();
        let fname = match path.file_name().and_then(|s| s.to_str()) { Some(f) => f.to_string(), None => continue };
        if !is_zone_archive(&fname) { continue; }
        zone_paths.push(path);
    }

    let baked: anyhow::Result<Vec<Option<String>>> = pool.install(|| {
        zone_paths
            .par_iter()
            .map(|path| -> anyhow::Result<Option<String>> {
                let short = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
                let obj = raw_dir.join(format!("{short}_obj.s3d"));
                let zdir = work_dir.join("zone").join(&short);
                std::fs::create_dir_all(&zdir)?;
                let glb = zdir.join(format!("{short}.glb"));
                let result = std::panic::catch_unwind(|| {
                    bake_zone(path, obj.exists().then_some(obj.as_path()), &glb)
                });
                match result {
                    Ok(Ok(())) => {
                        ingest_dir(cas, store, &format!("zone/{short}"), &zdir)?;
                        if let Err(e) = build_zonedoors_from_raw(cas, store, raw_dir, &short) {
                            tracing::warn!("zonedoors {short}: {}", short_err(&e));
                        }
                        Ok(Some(short))
                    }
                    Ok(Err(e)) => {
                        tracing::warn!("skip zone {short}: {}", short_err(&e));
                        Ok(None)
                    }
                    Err(payload) => {
                        let msg = payload
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
                            .unwrap_or("<non-string panic>");
                        tracing::warn!("skip zone {short}: bake_zone panicked: {}", short_err(&msg));
                        Ok(None)
                    }
                }
            })
            .collect()
    });

    let mut baked: Vec<String> = baked?.into_iter().flatten().collect();
    baked.sort();
    Ok(baked)
}

/// Build the "gameequip" set: decoded armor/body textures as `equiptex/<name>.png`
/// plus the baked `weapons.glb` for held-weapon models.
///
/// Raw S3D archives are no longer served directly: armor textures (previously the
/// `_amr`/`_chr` archives in `GAMEEQUIP_ARCHIVES`) are now pre-decoded here, and
/// weapon geometry (previously `gequip*.s3d`) is now bundled into `weapons.glb` by
/// `bake_weapons_glb` (added in Task 5). This removes the client's dependency on
/// the raw S3D format for both worn-armor textures and held-weapon models.
/// Fixed worn-armor texture archives (shared across races/genders).
const GAMEEQUIP_AMR_ARCHIVES: &[&str] = &[
    "global17_amr.s3d", "global18_amr.s3d", "global19_amr.s3d", "global20_amr.s3d",
    "global21_amr.s3d", "global22_amr.s3d", "global23_amr.s3d",
];

/// Archives the gameequip texture extraction scans: the fixed armor (`_amr`)
/// archives plus EVERY per-race character archive (`global*_chr*.s3d` — both
/// genders and `_chr2` supplements) found in `raw_dir`. Globbing the character
/// archives (rather than a hand-picked list) ensures MALE and female body-cloth
/// textures for all races are extracted; the old hand-picked list omitted most
/// male archives, so pieces like `elmch0003` were never served (#7).
fn equip_archives(raw_dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = GAMEEQUIP_AMR_ARCHIVES.iter().map(|s| s.to_string()).collect();
    if let Ok(rd) = std::fs::read_dir(raw_dir) {
        let mut chr: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                let l = n.to_lowercase();
                l.starts_with("global") && l.contains("_chr") && l.ends_with(".s3d")
            })
            .collect();
        chr.sort();
        v.extend(chr);
    }
    v
}

pub fn build_gameequip_from_raw(
    cas: &Cas,
    store: &ManifestStore,
    raw_dir: &Path,
) -> anyhow::Result<Manifest> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();

    // Extract decoded PNGs from the armor and body-texture archives.
    let archives = equip_archives(raw_dir);
    let arch_refs: Vec<&str> = archives.iter().map(|s| s.as_str()).collect();
    for (name, png) in crate::convert::extract_equip_textures(raw_dir, &arch_refs)? {
        files.push((format!("equiptex/{name}"), png));
    }

    // Bake all held-weapon models into a single GLB. `Ok(false)` means no gequip
    // archive was installed (nothing to bake) — that's fine; a broken archive that
    // *is* present surfaces as `Err` and must fail the build, not vanish silently.
    let wtmp = std::env::temp_dir().join("weapons.glb");
    if crate::convert::bake_weapons_glb(
        raw_dir,
        &["gequip.s3d","gequip2.s3d","gequip3.s3d","gequip4.s3d","gequip5.s3d","gequip6.s3d","gequip7.s3d","gequip8.s3d"],
        &wtmp,
    )? {
        files.push(("weapons.glb".to_string(), std::fs::read(&wtmp)?));
        let _ = std::fs::remove_file(&wtmp);
    }
    store.build_and_write(cas, "gameequip", &files, crate::compatibility::ReaderRequirements::legacy())
}

/// Build the "gamedata" set: the runtime TEXT game data the client needs but shouldn't read from
/// ~/eq_assets at runtime — the string table (eqstr_us.txt), spell DB (spells_us.txt), and the zone
/// maps tree (maps/, including the water-region maps/water/*.wtr). Files keep their relative paths
/// ("eqstr_us.txt", "maps/qcat.txt", "maps/water/qcat.wtr") so the client finds them in its cache.
pub fn build_gamedata_from_raw(
    cas: &Cas,
    store: &ManifestStore,
    raw_dir: &Path,
) -> anyhow::Result<Manifest> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for name in ["eqstr_us.txt", "spells_us.txt"] {
        let p = raw_dir.join(name);
        if p.exists() {
            files.push((name.to_string(), std::fs::read(&p)?));
        } else {
            tracing::warn!("gamedata: missing {name} in {}", raw_dir.display());
        }
    }
    // quests.json — server-derived quest-giver data (NOT a RoF2 client file), delivered through
    // gamedata so a server can ship custom quests the same way it ships custom zones. An operator
    // override in raw_dir wins; otherwise we bake the default bundled with the binary so quest
    // indicators work out of the box.
    {
        let override_p = raw_dir.join("quests.json");
        let bytes = if override_p.exists() {
            tracing::info!("gamedata: using operator quests.json from {}", override_p.display());
            std::fs::read(&override_p)?
        } else {
            include_bytes!("../content/quests.json").to_vec()
        };
        files.push(("quests.json".to_string(), bytes));
    }
    let maps = raw_dir.join("maps");
    if maps.is_dir() {
        let mut paths = Vec::new();
        collect_files(&maps, &mut paths)?;
        paths.sort();
        for p in paths {
            let rel = format!("maps/{}", p.strip_prefix(&maps)?.to_string_lossy().replace('\\', "/"));
            files.push((rel, std::fs::read(&p)?));
        }
    } else {
        tracing::warn!("gamedata: no maps/ dir in {}", raw_dir.display());
    }

    // Water maps are GENERATED from the zone WLD BSPs so their provenance always
    // matches the zone geometry we bake — a generated maps/water/<zone>.wtr
    // replaces any same-named file shipped in the raw maps/ tree.
    let mut generated = 0usize;
    if let Ok(entries) = std::fs::read_dir(raw_dir) {
        let mut zone_files: Vec<_> = entries
            .flatten()
            .filter(|e| is_zone_archive(&e.file_name().to_string_lossy()))
            .collect();
        zone_files.sort_by_key(|e| e.file_name());
        for e in zone_files {
            let name = e.file_name().to_string_lossy().to_string();
            let short = name.trim_end_matches(".s3d").to_string();
            match crate::bsp_regions::wtr_from_zone_s3d(&e.path()) {
                Ok(Some(wtr)) => {
                    let rel = format!("maps/water/{short}.wtr");
                    if let Some(slot) = files.iter_mut().find(|(p, _)| *p == rel) {
                        slot.1 = wtr;
                    } else {
                        files.push((rel, wtr));
                    }
                    generated += 1;
                }
                Ok(None) => {} // dry zone — nothing to flag
                Err(e) => tracing::warn!("gamedata: water map for {short} failed: {e:#}"),
            }
        }
    }
    tracing::info!("gamedata: generated {generated} water maps from zone geometry");
    store.build_and_write(cas, "gamedata", &files, crate::compatibility::ReaderRequirements::legacy())
}

/// What `build_audio_from_raw` produced.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AudioReport {
    /// `sound/<zone>` sets built.
    pub sound_sets: usize,
    /// `music/<name>` sets built.
    pub music_sets: usize,
    /// Files in the `sound/common` set (number table + global SFX oggs).
    pub common_files: usize,
    /// Distinct referenced WAV keys absent from the source index.
    pub missing_wavs: usize,
    /// `.xmi` MIDI files left out.
    pub xmi_skipped: usize,
    /// Sorted `music/<name>` sets whose source is XMI only.
    pub xmi_only_music_sets: Vec<String>,
}

#[derive(Default)]
struct AudioTranscodes {
    encoded: BTreeMap<String, Vec<u8>>,
    missing: usize,
    read_failures: usize,
    transcode_failures: usize,
}

/// Classify every distinct source before publishing any audio manifests.
fn transcode_all<F>(pool: &rayon::ThreadPool, keys: &[String], ext: &str, read: F) -> AudioTranscodes
where
    F: Fn(&str) -> anyhow::Result<Option<Vec<u8>>> + Sync,
{
    enum Outcome {
        Missing,
        ReadFailed(anyhow::Error),
        TranscodeFailed(anyhow::Error),
        Encoded(Vec<u8>),
    }
    let results: Vec<_> = pool.install(|| {
        keys.par_iter()
            .map(|key| match read(key) {
                Ok(Some(bytes)) => match crate::audio_encode::transcode_to_ogg(bytes, ext) {
                    Ok(ogg) => Outcome::Encoded(ogg),
                    Err(err) => Outcome::TranscodeFailed(err),
                },
                Ok(None) => Outcome::Missing,
                Err(err) => Outcome::ReadFailed(err),
            })
            .collect()
    });
    let mut batch = AudioTranscodes::default();
    for (key, outcome) in keys.iter().zip(results) {
        match outcome {
            Outcome::Missing => batch.missing += 1,
            Outcome::ReadFailed(err) => {
                batch.read_failures += 1;
                tracing::error!("audio: {key}.{ext}: source read failed: {err:#}");
            }
            Outcome::TranscodeFailed(err) => {
                batch.transcode_failures += 1;
                tracing::error!("audio: {key}.{ext}: transcode failed: {err:#}");
            }
            Outcome::Encoded(bytes) => {
                batch.encoded.insert(key.clone(), bytes);
            }
        }
    }
    batch
}

/// Build the audio sets (issue #32, djhenry/eqoxide#226). Everything is transcoded to
/// Ogg Vorbis so clients decode one open format:
///   * `sound/<zone>` — `sound/<zone>/emitters.json` (the resolved emitter manifest) plus
///     `sound/ogg/<name>.ogg` for every sound the zone's sndbnk references.
///   * `sound/common` — `sound/common/sounds.json` (the `soundassets.txt` number → name
///     table, the `animationsounds.txt` animation → number table and the `spellsnew.eff`
///     spell-effect → cast/land sound numbers) plus
///     `sound/ogg/<name>.ogg` for every numbered sound (spell, combat, UI, class/race SFX).
///   * `music/<name>` — `music/<name>.ogg` transcoded from the zone's `.mp3`. `.xmi`
///     (MIDI) is skipped: it needs a soundfont to render, which no open asset provides.
///
/// File paths are namespaced because clients assemble every set into one shared tree.
/// The shared `sound/ogg/` directory is safe: the encoding is deterministic, so the same
/// sound has identical bytes in every set that carries it.
pub fn build_audio_from_raw(
    cas: &Cas,
    store: &ManifestStore,
    raw_dir: &Path,
    pool: &rayon::ThreadPool,
) -> anyhow::Result<AudioReport> {
    use crate::audio;
    let requirements = crate::compatibility::ReaderRequirements::audio_ogg;
    let mut report = AudioReport::default();
    let sources = audio::AudioSources::index(raw_dir);

    // Parse every zone bank first so each distinct wav is transcoded exactly once.
    let mut zones: Vec<(String, audio::SoundBank, Vec<audio::RawEmitter>)> = Vec::new();
    for entry in std::fs::read_dir(raw_dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(zone) = name.strip_suffix("_sndbnk.eff") else { continue };
        let bank = audio::parse_sndbnk(&std::fs::read(entry.path())?);
        let raw = match std::fs::read(raw_dir.join(format!("{zone}_sounds.eff"))) {
            Ok(b) => audio::parse_sounds_eff(&b),
            Err(_) => Vec::new(), // sndbnk with no placements — still ship the (empty) manifest + sounds
        };
        zones.push((zone.to_string(), bank, raw));
    }
    zones.sort_by(|a, b| a.0.cmp(&b.0));

    let soundassets = std::fs::read_to_string(raw_dir.join("soundassets.txt"))
        .map(|t| audio::parse_soundassets(&t))
        .unwrap_or_default();
    let animsounds = std::fs::read_to_string(raw_dir.join("animationsounds.txt"))
        .map(|t| audio::parse_animationsounds(&t))
        .unwrap_or_default();

    let creatures = std::fs::read_to_string(raw_dir.join("racedata.txt"))
        .map(|t| audio::parse_racedata(&t))
        .unwrap_or_default();
    let spell_effects = std::fs::read(raw_dir.join("spellsnew.eff"))
        .map(|b| audio::parse_spell_effect_sounds(&b))
        .unwrap_or_default();

    let mut wanted: std::collections::BTreeSet<String> = soundassets.values().cloned().collect();
    for (_, bank, _) in &zones {
        wanted.extend(audio::bank_wav_names(bank));
    }
    let wanted: Vec<String> = wanted.into_iter().collect();
    let wavs = transcode_all(pool, &wanted, "wav", |key| sources.try_read_wav(key));
    report.missing_wavs = wavs.missing;

    let mut mp3s = BTreeMap::new();
    let mut xmis = BTreeSet::new();
    for entry in std::fs::read_dir(raw_dir)? {
        let path = entry?.path();
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_lowercase) else { continue };
        if ext.eq_ignore_ascii_case("mp3") {
            mp3s.insert(stem, path);
        } else if ext.eq_ignore_ascii_case("xmi") && path.is_file() {
            report.xmi_skipped += 1;
            xmis.insert(stem);
        }
    }
    report.xmi_only_music_sets = xmis.into_iter()
        .filter(|name| !mp3s.contains_key(name))
        .map(|name| format!("music/{name}"))
        .collect();
    let keys: Vec<_> = mp3s.keys().cloned().collect();
    let music = transcode_all(pool, &keys, "mp3", |key| {
        Ok(Some(std::fs::read(&mp3s[key])?))
    });
    let read_failures = wavs.read_failures + music.read_failures;
    let transcode_failures = wavs.transcode_failures + music.transcode_failures;
    anyhow::ensure!(
        read_failures == 0 && transcode_failures == 0,
        "audio build aborted before publishing manifests: {} unique WAV source(s) missing, {read_failures} source read failure(s), {transcode_failures} decode/encode failure(s)",
        report.missing_wavs,
    );
    let oggs = wavs.encoded;

    // --- sound/<zone> ---
    for (zone, bank, raw) in &zones {
        let manifest = audio::resolve_emitters(zone, bank, raw);
        let mut files: Vec<(String, Vec<u8>)> =
            vec![(format!("sound/{zone}/emitters.json"), serde_json::to_vec_pretty(&manifest)?)];
        let mut missing = 0usize;
        for base in audio::bank_wav_names(bank) {
            match oggs.get(&base) {
                Some(b) => files.push((format!("sound/ogg/{base}.ogg"), b.clone())),
                None => missing += 1,
            }
        }
        if missing > 0 {
            tracing::warn!("sound/{zone}: {missing} referenced WAV source(s) missing");
        }
        store.build_and_write(cas, &format!("sound/{zone}"), &files, requirements())?;
        report.sound_sets += 1;
    }

    // --- sound/common ---
    if !soundassets.is_empty() {
        #[derive(serde::Serialize)]
        struct Common<'a> {
            /// sound number → base name (file at `sound/ogg/<name>.ogg`); only entries that shipped.
            sounds: std::collections::BTreeMap<u32, &'a str>,
            /// animation code → sound number.
            animations: &'a std::collections::BTreeMap<String, u32>,
            /// spell-effect record (field 145 of `spells_us.txt`) → `[cast, land]` sound numbers;
            /// 0 for none, and only numbers present in `sounds`.
            spell_effects: std::collections::BTreeMap<u32, [u32; 2]>,
            /// race → `[male, female]` sound numbers by slot (see `audio::parse_racedata`); a number
            /// that did not ship is 0.
            creatures: std::collections::BTreeMap<u32, [[u32; audio::CREATURE_SLOTS]; 2]>,
        }
        let shipped: std::collections::BTreeMap<u32, &str> = soundassets
            .iter()
            .filter(|(_, n)| oggs.contains_key(*n))
            .map(|(k, n)| (*k, n.as_str()))
            .collect();
        let spell_effects = spell_effects
            .iter()
            .filter_map(|(&i, &[cast, land])| {
                let keep = |n: u32| if shipped.contains_key(&n) { n } else { 0 };
                let pair = [keep(cast), keep(land)];
                (pair != [0, 0]).then_some((i, pair))
            })
            .collect();
        let creatures = creatures
            .iter()
            .filter_map(|(&race, sets)| {
                let mut sets = *sets;
                for n in sets.iter_mut().flatten() {
                    if !shipped.contains_key(n) {
                        *n = 0;
                    }
                }
                sets.iter().flatten().any(|&n| n != 0).then_some((race, sets))
            })
            .collect();
        let table = Common { sounds: shipped, animations: &animsounds, spell_effects, creatures };
        let mut files: Vec<(String, Vec<u8>)> =
            vec![("sound/common/sounds.json".to_string(), serde_json::to_vec_pretty(&table)?)];
        let names: std::collections::BTreeSet<&str> = table.sounds.values().copied().collect();
        for n in names {
            files.push((format!("sound/ogg/{n}.ogg"), oggs[n].clone()));
        }
        report.common_files = files.len();
        store.build_and_write(cas, "sound/common", &files, requirements())?;
    }

    for (name, ogg) in music.encoded {
        let files = vec![(format!("music/{name}.ogg"), ogg)];
        store.build_and_write(cas, &format!("music/{name}"), &files, requirements())?;
        report.music_sets += 1;
    }
    Ok(report)
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

pub fn ingest_dir(
    cas: &Cas,
    store: &ManifestStore,
    set: &str,
    dir: &Path,
) -> anyhow::Result<Manifest> {
    let mut paths = Vec::new();
    collect_files(dir, &mut paths)?;
    paths.sort();

    let mut files = Vec::new();
    for p in paths {
        let rel = p
            .strip_prefix(dir)?
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = std::fs::read(&p)?;
        files.push((rel, bytes));
    }
    store.build_and_write(cas, set, &files, crate::compatibility::ReaderRequirements::legacy())
}

#[cfg(test)]
mod tests {
    use super::is_zone_archive;
    use super::resolve_jobs;

    #[test]
    fn bundled_quests_json_is_valid() {
        // The default baked into gamedata when the operator has no raw_dir override.
        let bytes = include_bytes!("../content/quests.json");
        let v: serde_json::Value = serde_json::from_slice(bytes).expect("bundled quests.json parses");
        assert!(v.as_object().is_some_and(|m| !m.is_empty()), "bundled quests.json has zones");
    }

    #[test]
    fn zone_vs_companion_archives() {
        // real zones
        for z in ["qeynos.s3d", "acrylia.s3d", "qey2hh1.s3d", "freporte.s3d", "poair.s3d"] {
            assert!(is_zone_archive(z), "{z} should be a zone");
        }
        // companion / non-zone archives
        for c in [
            "qeynos_obj.s3d", "acrylia_chr2.s3d", "greatdivide_obj2.s3d",
            "lgequip_amr2.s3d", "global_chr.s3d", "gequip.s3d", "sky.s3d",
            "qeynos_chr.s3d", "qeynos_amr.s3d",
        ] {
            assert!(!is_zone_archive(c), "{c} should NOT be a zone");
        }
    }

    #[test]
    fn equip_archives_scan_both_genders_all_races() {
        // Issue #7: the equip-texture extraction must scan MALE race archives too.
        // equip_archives globs every global*_chr*.s3d so male body cloth (e.g.
        // globalelm_chr.s3d's elmch0003) is extracted, not just the female archive.
        let dir = tempfile::tempdir().unwrap();
        for f in ["globalelf_chr.s3d", "globalelm_chr.s3d", "globalhuf_chr.s3d",
                  "globalhum_chr.s3d", "globalelm_chr2.s3d", "global_chr.s3d",
                  "blackburrow_chr.s3d", "qeynos.s3d", "gequip.s3d"] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        let a = super::equip_archives(dir.path());
        for want in ["globalelm_chr.s3d", "globalelf_chr.s3d", "globalhuf_chr.s3d",
                     "globalhum_chr.s3d", "globalelm_chr2.s3d", "global_chr.s3d"] {
            assert!(a.iter().any(|s| s == want), "must scan {want}, got {a:?}");
        }
        assert!(a.iter().any(|s| s == "global17_amr.s3d"), "keeps fixed armor archives");
        for no in ["blackburrow_chr.s3d", "qeynos.s3d", "gequip.s3d"] {
            assert!(!a.iter().any(|s| s == no), "must not scan non-global/non-chr {no}");
        }
    }

    #[test]
    #[ignore = "requires ~/eq_assets/everquest_rof2"]
    fn male_cloth_textures_extracted_from_real_assets() {
        // #7 end-to-end: the male wood-elf chest sub-piece elmch0003 must now be
        // extracted, and male coverage should roughly match the female's.
        let home = std::env::var("HOME").unwrap();
        let raw = std::path::PathBuf::from(format!("{home}/eq_assets/everquest_rof2"));
        if !raw.join("globalelm_chr.s3d").exists() { eprintln!("skip"); return; }
        let archives = super::equip_archives(&raw);
        let refs: Vec<&str> = archives.iter().map(|s| s.as_str()).collect();
        let out = crate::convert::extract_equip_textures(&raw, &refs).unwrap();
        let names: std::collections::HashSet<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains("elmch0003.png"), "male chest variant-03 must be extracted (#7)");
        let count = |race: &str| out.iter().filter(|(n, _)| n.starts_with(race)).count();
        let (elm, elf) = (count("elm"), count("elf"));
        // Male coverage should now roughly match female (was ~111 vs 187 before the
        // fix); allow minor genuine per-gender asset asymmetry.
        assert!(elm * 10 >= elf * 9, "male coverage {elm} should be within 10% of female {elf}");
        eprintln!("equip textures: elm={elm} elf={elf} total={}", out.len());
    }

    #[test]
    fn gnoll_glb_baked_from_real_gnoll_not_gnome() {
        // Issue #5: gnoll.glb must come from the actual gnoll model (blackburrow_chr.s3d,
        // model code GNN), not the gnome archive globalgnm_chr.s3d.
        let (src, code, _) = super::COMMON_MODELS
            .iter()
            .find(|(_, _, out)| *out == "gnoll.glb")
            .expect("gnoll.glb entry present");
        assert_eq!(*src, "blackburrow_chr.s3d", "gnoll source archive");
        assert_eq!(*code, Some("GNN"), "gnoll model code");
        assert_ne!(*src, "globalgnm_chr.s3d", "must not be the gnome placeholder");
    }

    #[test]
    fn skeleton_glb_baked_from_the_47_bone_rig() {
        // eqoxide#704: skeleton.glb must come from the 47-bone SKE in global6_chr.s3d, the only
        // SKE rig any archive carries combat (C-family) animation for. The 25-bone SKE in
        // global_chr.s3d has no combat clip anywhere, so baking it can never produce a melee swing.
        let (src, code, _) = super::COMMON_MODELS
            .iter()
            .find(|(_, _, out)| *out == "skeleton.glb")
            .expect("skeleton.glb entry present");
        assert_eq!(*src, "global6_chr.s3d", "skeleton source archive (47-bone SKE_HS_DEF)");
        assert_eq!(*code, Some("SKE"), "skeleton model code");
        assert_ne!(*src, "global_chr.s3d", "must not be the combat-less 25-bone SKE");
    }

    #[test]
    fn resolve_jobs_honors_explicit_request() {
        assert_eq!(resolve_jobs(Some(3)), 3);
        assert_eq!(resolve_jobs(Some(1)), 1);
    }

    #[test]
    fn resolve_jobs_default_is_at_least_one() {
        assert!(resolve_jobs(None) >= 1);
    }
}
