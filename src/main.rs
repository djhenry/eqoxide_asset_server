use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};
use eqoxide_asset_server::auth::TokenIssuer;
use eqoxide_asset_server::build::ingest_dir;
use eqoxide_asset_server::cas::Cas;
use eqoxide_asset_server::db::MariaAccountStore;
use eqoxide_asset_server::manifest::ManifestStore;
use eqoxide_asset_server::server::{serve, AppState};

#[derive(Parser)]
#[command(name = "eqoxide-assets")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Inventory unsupported EQG zone sources without baking or publishing assets.
    InventoryZones {
        #[arg(long)] raw: PathBuf,
        /// Print a deterministic machine-readable report.
        #[arg(long)] json: bool,
    },
    /// Resolve binary EQG zone source records and print JSON diagnostics; no bake.
    InspectEqgZone {
        #[arg(long)] archive: PathBuf,
        /// Explicit loose binary zone descriptor.
        #[arg(long, conflicts_with = "member", required_unless_present = "member")]
        descriptor: Option<PathBuf>,
        /// Explicit descriptor member in the selected archive.
        #[arg(long, conflicts_with = "descriptor", required_unless_present = "descriptor")]
        member: Option<String>,
    },
    /// Export a render-only EQG zone GLB for inspection; no gameplay assets are published.
    ExportEqgPreview {
        #[arg(long)] archive: PathBuf,
        #[arg(long, conflicts_with = "member", required_unless_present = "member")]
        descriptor: Option<PathBuf>,
        #[arg(long, conflicts_with = "descriptor", required_unless_present = "descriptor")]
        member: Option<String>,
        /// Staging GLB path. Replaced only after successful conversion.
        #[arg(long)] out: PathBuf,
    },
    /// Export isolated default static collision candidates; no gameplay publication.
    ExportEqgCollision {
        #[arg(long)] archive: PathBuf,
        #[arg(long, conflicts_with = "member", required_unless_present = "member")]
        descriptor: Option<PathBuf>,
        #[arg(long, conflicts_with = "descriptor", required_unless_present = "descriptor")]
        member: Option<String>,
        /// Staging GLB path. Replaced only after successful conversion.
        #[arg(long)] out: PathBuf,
    },
    /// Chunk a directory of derived assets into the CAS + a manifest.
    Build {
        #[arg(long)] set: Option<String>,
        #[arg(long)] from: Option<PathBuf>,
        #[arg(long)] raw: Option<PathBuf>,
        #[arg(long)] out: PathBuf,
        /// With --raw: bake only zones, skip the `common` model set (leaves an
        /// existing common untouched; avoids re-converting character archives).
        #[arg(long)] zones_only: bool,
        /// With --raw: skip zone baking; run common + gamedata + gameequip only.
        /// Lets you re-convert character/equipment archives without touching the
        /// existing zone GLBs. All sets bake from the same RoF2 client install
        /// (~/eq_assets/everquest_rof2) — there is no separate zone source.
        #[arg(long)] no_zones: bool,
        /// Number of worker threads for conversion (default: all-but-one core).
        #[arg(long, short = 'j', value_parser = clap::value_parser!(u32).range(1..))]
        jobs: Option<u32>,
        /// Allow a set to publish fewer files than its current `latest`. Refused by
        /// default: a shrinking set is nearly always a failed bake (#45). Pass this
        /// only when the removal is intentional.
        #[arg(long)] allow_shrink: bool,
    },
    /// Convert a single `.s3d` archive to a `.glb` model (skinned by default).
    /// Useful for producing one race/character model without re-baking the whole set.
    Convert {
        /// Path to the input `.s3d` archive.
        #[arg(long)] archive: PathBuf,
        /// Output `.glb` path.
        #[arg(long)] out: PathBuf,
        /// Select a single model by its 3-char EQ code (e.g. "SKE") from a
        /// multi-model archive. Omit for one-model-per-archive `global*_chr.s3d`.
        #[arg(long)] model_code: Option<String>,
        /// Convert as a static (non-skinned) model.
        #[arg(long)] static_model: bool,
    },
    /// Print the skeleton bone names and animation track-name prefixes inside a
    /// character `.s3d` archive (diagnostic for missing animations).
    Analyze {
        #[arg(long)] archive: PathBuf,
    },
    /// Run the HTTP asset server.
    Serve {
        #[arg(long)] data: PathBuf,
        #[arg(long, default_value = "0.0.0.0:8088")] addr: SocketAddr,
        /// EQEmu DB URL for account validation. Not required (and not connected)
        /// when --no-auth-required is set.
        #[arg(long, env = "EQEMU_DB_URL")] db: Option<String>,
        #[arg(long)] secret_file: PathBuf,
        /// DEV ONLY: serve assets without any credential/token check, and skip the
        /// MariaDB connection entirely. Lets tools pull models without the EQEmu
        /// login flow. Do NOT enable on a public/production server.
        #[arg(long)] no_auth_required: bool,
    },
    /// Migrate an existing store from the legacy manifests to the reader-versioned
    /// store (idempotent). Reuses existing chunks — no re-derivation. Run once when cutting a
    /// deployment over to reader envelopes and revision-based ETags.
    Migrate {
        #[arg(long)] data: PathBuf,
    },
}

fn load_secret(path: &PathBuf) -> [u8; 32] {
    let raw = std::fs::read(path).expect("read secret file");
    *blake3::hash(&raw).as_bytes()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Default to `info`, not the `ERROR` that `from_default_env()` falls back to with no
    // RUST_LOG set. Every skip warning below is emitted at warn!, so the old default hid
    // exactly the diagnostics that would have exposed #45 as it happened.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    match Cli::parse().cmd {
        Cmd::ExportEqgPreview { archive, descriptor, member, out } => {
            use eqoxide_asset_server::eqg::{load_binary_zone, DescriptorSource};
            let source = match (&descriptor, &member) {
                (Some(path), None) => DescriptorSource::Loose(path),
                (None, Some(name)) => DescriptorSource::Archive(name),
                _ => anyhow::bail!("select exactly one descriptor provider"),
            };
            let scene = load_binary_zone(&archive, source)?;
            let report = eqoxide_asset_server::eqg::export::export_preview(&scene, &out)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Cmd::ExportEqgCollision { archive, descriptor, member, out } => {
            use eqoxide_asset_server::eqg::{load_binary_zone, DescriptorSource};
            let source = match (&descriptor, &member) {
                (Some(path), None) => DescriptorSource::Loose(path),
                (None, Some(name)) => DescriptorSource::Archive(name),
                _ => anyhow::bail!("select exactly one descriptor provider"),
            };
            let scene = load_binary_zone(&archive, source)?;
            let report = eqoxide_asset_server::eqg::collision::export_collision(&scene, &out)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Cmd::InspectEqgZone { archive, descriptor, member } => {
            use eqoxide_asset_server::eqg::{load_binary_zone, DescriptorSource};
            let source = match (&descriptor, &member) {
                (Some(path), None) => DescriptorSource::Loose(path),
                (None, Some(name)) => DescriptorSource::Archive(name),
                _ => anyhow::bail!("select exactly one descriptor provider"),
            };
            let scene = load_binary_zone(&archive, source)?;
            let report = eqoxide_asset_server::eqg::report::summary(&scene);
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Cmd::InventoryZones { raw, json } => {
            let report = eqoxide_asset_server::zone_source::inventory_zones(&raw)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!("{}", report.summary());
                for candidate in &report.candidates {
                    println!("{}: {} recognized descriptor(s), selection not attempted", candidate.archive, candidate.descriptors.len());
                }
                for error in &report.errors {
                    eprintln!("{}: {}", error.resource, error.message);
                }
            }
            anyhow::ensure!(report.errors.is_empty(), "inventory incomplete: {} error(s)", report.errors.len());
            Ok(())
        }
        Cmd::Build { set, from, raw, out, zones_only, no_zones, jobs, allow_shrink } => {
            let cas = Cas::new(&out);
            let store = ManifestStore::new(&out).allow_shrink(allow_shrink);
            if let Some(raw_dir) = raw {
                let n = eqoxide_asset_server::build::resolve_jobs(jobs.map(|j| j as usize));
                let pool = rayon::ThreadPoolBuilder::new().num_threads(n).build()?;
                println!("building with {n} worker thread(s)");
                let work = out.join("work");
                if !zones_only {
                    let rep = eqoxide_asset_server::build::build_from_raw(&cas, &store, &raw_dir, &work, &pool)?;
                    println!(
                        "built {} set(s) from raw archives (converted {} of {} models; {} archive(s) absent, {} conversion(s) failed)",
                        rep.manifests.len(), rep.converted, rep.expected, rep.absent, rep.failed,
                    );
                }
                if !no_zones {
                    let zones = eqoxide_asset_server::build::build_zones_from_raw(&cas, &store, &raw_dir, &work, &pool)?;
                    println!("baked {} zone(s): {}", zones.len(), zones.join(", "));
                } else {
                    println!("--no-zones: skipping zone baking (existing zone GLBs preserved)");
                }
                let gd = eqoxide_asset_server::build::build_gamedata_from_raw(&cas, &store, &raw_dir)?;
                println!("built 'gamedata' set {} ({} files)", gd.digest, gd.files.len());
                let ge = eqoxide_asset_server::build::build_gameequip_from_raw(&cas, &store, &raw_dir)?;
                println!("built 'gameequip' set {} ({} files)", ge.digest, ge.files.len());
                let au = eqoxide_asset_server::build::build_audio_from_raw(&cas, &store, &raw_dir, &pool)?;
                println!(
                    "built {} Ogg Vorbis 'sound/<zone>' set(s) and {} 'music/<name>' set(s). Published {} 'sound/common' file(s). {} unique WAV source(s) missing, {} .xmi file(s) skipped",
                    au.sound_sets, au.music_sets, au.common_files, au.missing_wavs, au.xmi_skipped,
                );
                if !au.xmi_only_music_sets.is_empty() {
                    println!("XMI-only music sets omitted: {}", au.xmi_only_music_sets.join(", "));
                }
            } else {
                let set = set.expect("--set required without --raw");
                let from = from.expect("--from required without --raw");
                let m = ingest_dir(&cas, &store, &set, &from)?;
                println!("built set '{}' {} ({} files)", m.set, m.digest, m.files.len());
            }
            Ok(())
        }
        Cmd::Convert { archive, out, model_code, static_model } => {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // EQG archives (boat/ship models like row.eqg) use the EQGM `.mod` mesh format, not WLD.
            if archive.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("eqg")) {
                eqoxide_asset_server::convert::eqg_to_glb_model(&archive, &out)?;
                let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
                println!("converted (EQG) {} -> {} ({} bytes)", archive.display(), out.display(), bytes);
                return Ok(());
            }
            eqoxide_asset_server::convert::s3d_to_glb_model(
                &archive, &out, !static_model, model_code.as_deref(),
            )?;
            let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            println!("converted {} -> {} ({} bytes)", archive.display(), out.display(), bytes);
            Ok(())
        }
        Cmd::Analyze { archive } => {
            eqoxide_asset_server::convert::analyze_anims(&archive)
        }
        Cmd::Serve { data, addr, db, secret_file, no_auth_required } => {
            let accounts: Arc<dyn eqoxide_asset_server::auth::AccountStore> = if no_auth_required {
                tracing::warn!("--no-auth-required: serving assets WITHOUT auth (dev mode); skipping MariaDB");
                Arc::new(eqoxide_asset_server::auth::FakeAccountStore { creds: Default::default() })
            } else {
                let url = db.expect("--db (or EQEMU_DB_URL) required unless --no-auth-required");
                Arc::new(MariaAccountStore::connect(&url).await?)
            };
            let state = AppState {
                cas: Arc::new(Cas::new(&data)),
                manifests: Arc::new(ManifestStore::new(&data)),
                accounts,
                tokens: Arc::new(TokenIssuer::new(load_secret(&secret_file), Duration::from_secs(3600))),
                no_auth: no_auth_required,
            };
            serve(state, addr).await
        }
        Cmd::Migrate { data } => {
            let store = ManifestStore::new(&data);
            let (mut migrated, mut skipped) = (0u32, 0u32);
            for set in store.all_sets() {
                match store.migrate_to_digest(&set)? {
                    Some(d) => { println!("migrated {set} -> {}", &d[..12]); migrated += 1; }
                    None => skipped += 1,
                }
            }
            println!("migrate: {migrated} migrated, {skipped} already reader-versioned");
            Ok(())
        }
    }
}
