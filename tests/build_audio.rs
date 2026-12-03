//! `build_audio_from_raw` ships only open-format (Ogg Vorbis) audio, a `sound/common`
//! number table, and skips `.xmi` (issue #32, djhenry/eqoxide#226).

use std::{collections::HashMap, sync::Arc, time::Duration};

use eqoxide_asset_server::auth::{FakeAccountStore, TokenIssuer};
use eqoxide_asset_server::build::build_audio_from_raw;
use eqoxide_asset_server::cas::Cas;
use eqoxide_asset_server::manifest::{FileEntry, ManifestStore};
use eqoxide_asset_server::server::{router, AppState};
use eqoxide_asset_server::sync_client::SyncClient;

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

// Synthetic MPEG-1 Layer III stereo frames at 128 kbps and 44.1 kHz.
// Zero side information and spectral data decode as silence.
fn silent_mp3() -> Vec<u8> {
    let mut frame = vec![0; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    frame.repeat(12)
}

#[tokio::test]
async fn audio_sets_are_ogg_with_a_common_number_table() {
    let raw = tempfile::tempdir().unwrap();
    let r = raw.path();
    std::fs::create_dir_all(r.join("sounds")).unwrap();
    std::fs::write(r.join("sounds/WaterIn.wav"), wav(22050, 6000)).unwrap();
    std::fs::write(r.join("sounds/torch3d.wav"), wav(22050, 6000)).unwrap();
    std::fs::write(r.join("soundassets.txt"), "1^Unknown\n100^WaterIn.WAV\n200^missing.wav\n201^MISSING.WAV\n301^waterin.mp3\n302^waterin.OGG\n").unwrap();
    std::fs::write(r.join("animationsounds.txt"), "SLPR_BA_1_CHM^100\n").unwrap();
    let mut spells = vec![0; 268];
    spells[64..68].copy_from_slice(&100u32.to_le_bytes());
    spells[200..204].copy_from_slice(&200u32.to_le_bytes());
    std::fs::write(r.join("spellsnew.eff"), spells).unwrap();
    let mut creature = vec!["0"; 1 + 2 * eqoxide_asset_server::audio::CREATURE_SLOTS];
    creature[..3].copy_from_slice(&["3", "100", "200"]);
    std::fs::write(r.join("racedata.txt"), creature.join("^")).unwrap();
    std::fs::write(
        r.join("qeynos_sndbnk.eff"),
        "EMIT\ntorch3d\nwaterin\nmissing\nLOOP\n",
    )
    .unwrap();
    std::fs::write(r.join("qeynos.xmi"), b"XMI").unwrap();
    std::fs::write(r.join("alpha.XMI"), b"XMI").unwrap();
    std::fs::write(r.join("theme.xmi"), b"XMI").unwrap();
    std::fs::write(r.join("Theme.MP3"), silent_mp3()).unwrap();

    let data = tempfile::tempdir().unwrap();
    let cas = Cas::new(data.path());
    let store = ManifestStore::new(data.path());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let rep = build_audio_from_raw(&cas, &store, r, &pool).unwrap();

    assert_eq!(rep.sound_sets, 1);
    assert_eq!(rep.music_sets, 1);
    assert_eq!(rep.xmi_skipped, 3);
    assert_eq!(
        rep.missing_wavs, 1,
        "the missing WAV is shared across references"
    );
    assert_eq!(rep.xmi_only_music_sets, ["music/alpha", "music/qeynos"]);
    eprintln!("synthetic audio build: {rep:?}");

    let zone = store.load_latest("sound/qeynos").unwrap();
    let mut paths: Vec<_> = zone.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort();
    assert_eq!(
        paths,
        vec![
            "sound/ogg/torch3d.ogg",
            "sound/ogg/waterin.ogg",
            "sound/qeynos/emitters.json"
        ]
    );

    let common = store.load_latest("sound/common").unwrap();
    let mut paths: Vec<_> = common.files.iter().map(|f| f.path.as_str()).collect();
    paths.sort();
    assert_eq!(
        paths,
        vec!["sound/common/sounds.json", "sound/ogg/waterin.ogg"]
    );

    let table = common
        .files
        .iter()
        .find(|f| f.path == "sound/common/sounds.json")
        .unwrap();
    let mut bytes = Vec::new();
    for c in &table.chunks {
        bytes.extend(cas.get(c).unwrap());
    }
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(v["sounds"]["100"], "waterin");
    for key in ["200", "201", "301", "302"] {
        assert!(
            v["sounds"].get(key).is_none(),
            "unshipped sound {key} is not advertised"
        );
    }
    assert_eq!(v["animations"]["SLPR_BA_1_CHM"], 100);
    assert_eq!(v["spell_effects"]["0"], serde_json::json!([100, 0]));
    assert_eq!(v["creatures"]["3"][0][0], 100);
    assert_eq!(v["creatures"]["3"][0][1], 0);

    let music = store.load_latest("music/theme").unwrap();
    assert_eq!(music.files[0].path, "music/theme.ogg");
    assert!(store.latest_digest("music/alpha").is_none());
    assert!(store.latest_digest("music/qeynos").is_none());
    for manifest in [&zone, &common, &music] {
        manifest.requirements.check_supported().unwrap();
        assert_eq!(manifest.requirements.reader_version, 1);
        assert!(manifest
            .requirements
            .capabilities
            .iter()
            .any(|c| c == "audio-ogg-v1"));
        assert!(manifest
            .requirements
            .capabilities
            .iter()
            .any(|c| c == "legacy-assets-v1"));
    }
    let shared = |files: &[FileEntry]| {
        files
            .iter()
            .find(|f| f.path == "sound/ogg/waterin.ogg")
            .unwrap()
            .chunks
            .clone()
    };
    assert_eq!(shared(&zone.files), shared(&common.files));
    for f in zone
        .files
        .iter()
        .chain(&common.files)
        .chain(&music.files)
        .filter(|f| f.path.ends_with(".ogg"))
    {
        let first = cas.get(&f.chunks[0]).unwrap();
        assert_eq!(&first[..4], b"OggS", "{}", f.path);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = AppState {
        cas: Arc::new(cas),
        manifests: Arc::new(store),
        accounts: Arc::new(FakeAccountStore {
            creds: HashMap::new(),
        }),
        tokens: Arc::new(TokenIssuer::new([5; 32], Duration::from_secs(3600))),
        no_auth: true,
    };
    let server = tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    let http = reqwest::Client::new();
    for manifest in [&zone, &common, &music] {
        let request = |capabilities| {
            http.get(format!("{base}/manifest/{}", manifest.set))
                .header("X-Eqoxide-Asset-Readers", "1")
                .header("X-Eqoxide-Asset-Capabilities", capabilities)
        };
        let tag = format!("\"{}\"", manifest.revision);
        let old = request("legacy-assets-v1")
            .header("If-None-Match", &tag)
            .send()
            .await
            .unwrap();
        assert_eq!(old.status(), 409);
        let incompatible = old.json::<serde_json::Value>().await.unwrap();
        assert_eq!(incompatible["reason"], "asset_reader_incompatible");
        assert_eq!(incompatible["reader_version"], 1);
        let new = request("legacy-assets-v1,audio-ogg-v1");
        assert_eq!(new.try_clone().unwrap().send().await.unwrap().status(), 200);
        assert_eq!(
            new.header("If-None-Match", &tag)
                .send()
                .await
                .unwrap()
                .status(),
            304
        );
    }
    let synced = tempfile::tempdir().unwrap();
    let local = Cas::new(synced.path());
    let sync = SyncClient::login(&base, "synthetic", "synthetic")
        .await
        .unwrap();
    assert!(
        sync.sync_set("music/theme", &local)
            .await
            .unwrap()
            .chunks_downloaded
            > 0
    );
    assert!(local.has(&music.files[0].chunks[0]));
    server.abort();
    let _ = server.await;
}

#[test]
fn corrupt_audio_aborts_before_replacing_any_audio_manifest() {
    let _ = tracing_subscriber::fmt().with_test_writer().try_init();
    let raw = tempfile::tempdir().unwrap();
    let r = raw.path();
    std::fs::write(r.join("theme.mp3"), silent_mp3()).unwrap();
    std::fs::write(r.join("fixture.wav"), wav(22050, 6_000)).unwrap();
    std::fs::write(r.join("soundassets.txt"), "1^fixture.wav\n2^absent.wav\n").unwrap();
    std::fs::write(r.join("qeynos_sndbnk.eff"), "EMIT\nfixture\nabsent\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let cas = Cas::new(data.path());
    let store = ManifestStore::new(data.path());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    build_audio_from_raw(&cas, &store, r, &pool).unwrap();
    let sets = ["sound/common", "sound/qeynos", "music/theme"];
    let before = sets.map(|name| store.load_latest(name).unwrap().revision);

    std::fs::write(r.join("fixture.wav"), wav(22050, 7_000)).unwrap();
    std::fs::write(r.join("broken.mp3"), b"not an mp3").unwrap();
    let mut damaged = silent_mp3();
    // Granule zero, channel zero: 20 side-info bits plus the 12-bit
    // part length precede the 9-bit big_values field. 511 is invalid.
    damaged[4 * 417 + 8..4 * 417 + 10].copy_from_slice(&[0xff, 0x80]);
    std::fs::write(r.join("theme.mp3"), damaged).unwrap();
    let error = build_audio_from_raw(&cas, &store, r, &pool).unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic.contains("1 unique WAV source(s) missing"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("2 decode/encode failure(s)"),
        "{diagnostic}"
    );
    eprintln!("{diagnostic}");
    assert_eq!(
        before,
        sets.map(|name| store.load_latest(name).unwrap().revision)
    );
    assert!(store.latest_digest("music/broken").is_none());
}

#[test]
fn indexed_unreadable_wav_is_distinct_from_missing_wav() {
    let raw = tempfile::tempdir().unwrap();
    let r = raw.path();
    // The WAV index sees the path, but reading a directory as audio must fail.
    std::fs::create_dir(r.join("unreadable.wav")).unwrap();
    std::fs::write(
        r.join("soundassets.txt"),
        "1^absent.wav\n2^unreadable.wav\n",
    )
    .unwrap();
    let data = tempfile::tempdir().unwrap();
    let cas = Cas::new(data.path());
    let store = ManifestStore::new(data.path());
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let error = build_audio_from_raw(&cas, &store, r, &pool).unwrap_err();
    let diagnostic = format!("{error:#}");
    assert!(
        diagnostic.contains("1 unique WAV source(s) missing"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("1 source read failure(s)"),
        "{diagnostic}"
    );
    assert!(
        diagnostic.contains("0 decode/encode failure(s)"),
        "{diagnostic}"
    );
    assert!(store.all_sets().is_empty());
}

/// Manual smoke over a real client install:
/// `EQ_RAW_DIR=~/eq_assets/everquest_rof2 cargo test --release --test build_audio -- --ignored --nocapture`
#[test]
#[ignore]
fn real_install_audio_bakes() {
    let Ok(raw) = std::env::var("EQ_RAW_DIR") else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .try_init();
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
