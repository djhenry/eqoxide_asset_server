//! `build_audio_from_raw` ships only open-format (Ogg Vorbis) audio, a `sound/common`
//! number table, and skips `.xmi` (issue #32, djhenry/eqoxide#226).

use eqoxide_asset_server::build::build_audio_from_raw;
use eqoxide_asset_server::cas::Cas;
use eqoxide_asset_server::manifest::ManifestStore;

fn wav(rate: u32, frames: usize) -> Vec<u8> {
    let mut data = Vec::new();
    for i in 0..frames {
        let s = ((i as f32 * 330.0 * std::f32::consts::TAU / rate as f32).sin() * 9000.0) as i16;
        data.extend_from_slice(&s.to_le_bytes());
    }
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    w
}

#[test]
fn audio_sets_are_ogg_with_a_common_number_table() {
    let raw = tempfile::tempdir().unwrap();
    let r = raw.path();
    std::fs::create_dir_all(r.join("sounds")).unwrap();
    std::fs::write(r.join("sounds/WaterIn.wav"), wav(22050, 6000)).unwrap();
    std::fs::write(r.join("sounds/torch3d.wav"), wav(22050, 6000)).unwrap();
    std::fs::write(r.join("soundassets.txt"), "1^Unknown\n100^WaterIn.WAV\n200^missing.wav\n").unwrap();
    std::fs::write(r.join("animationsounds.txt"), "SLPR_BA_1_CHM^100\n").unwrap();
    std::fs::write(r.join("qeynos_sndbnk.eff"), "EMIT\ntorch3d\nLOOP\n").unwrap();
    std::fs::write(r.join("qeynos.xmi"), b"XMI").unwrap();
    std::fs::write(r.join("broken.mp3"), b"not an mp3").unwrap();

    let data = tempfile::tempdir().unwrap();
    let cas = Cas::new(data.path());
    let store = ManifestStore::new(data.path());
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let rep = build_audio_from_raw(&cas, &store, r, &pool).unwrap();

    assert_eq!(rep.sound_sets, 1);
    assert_eq!(rep.music_sets, 0, "a broken mp3 must not publish a music set");
    assert_eq!(rep.xmi_skipped, 1);
    assert_eq!(rep.failed, 2, "missing.wav and broken.mp3");

    let zone = store.load_latest("sound/qeynos").unwrap();
    let mut paths: Vec<_> = zone.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort();
    assert_eq!(paths, vec!["sound/ogg/torch3d.ogg", "sound/qeynos/emitters.json"]);

    let common = store.load_latest("sound/common").unwrap();
    let mut paths: Vec<_> = common.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort();
    assert_eq!(paths, vec!["sound/common/sounds.json", "sound/ogg/waterin.ogg"]);

    let table = common.files.iter().find(|f| f.path == "sound/common/sounds.json").unwrap();
    let mut bytes = Vec::new();
    for c in &table.chunks {
        bytes.extend(cas.get(c).unwrap());
    }
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["sounds"]["100"], "waterin");
    assert!(v["sounds"].get("200").is_none(), "unshipped sounds are not advertised");
    assert_eq!(v["animations"]["SLPR_BA_1_CHM"], 100);

    // Every shipped audio file is Ogg.
    for f in zone.files.iter().chain(common.files.iter()).filter(|f| f.path.ends_with(".ogg")) {
        let first = cas.get(&f.chunks[0]).unwrap();
        assert_eq!(&first[..4], b"OggS", "{}", f.path);
    }
}

/// Manual smoke over a real client install:
/// `EQ_RAW_DIR=~/eq_assets/everquest_rof2 cargo test --release --test build_audio -- --ignored --nocapture`
#[test]
#[ignore]
fn real_install_audio_bakes() {
    let Ok(raw) = std::env::var("EQ_RAW_DIR") else { return };
    let _ = tracing_subscriber::fmt().with_writer(std::io::stderr).try_init();
    let data = tempfile::tempdir().unwrap();
    let cas = Cas::new(data.path());
    let store = ManifestStore::new(data.path());
    let pool = rayon::ThreadPoolBuilder::new().build().unwrap();
    let t = std::time::Instant::now();
    let rep = build_audio_from_raw(&cas, &store, std::path::Path::new(&raw), &pool).unwrap();
    eprintln!("{rep:?} in {:?}", t.elapsed());
    eprintln!("store bytes: {}", dir_size(data.path()));
}

fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => dir_size(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        })
        .unwrap_or(0)
}
