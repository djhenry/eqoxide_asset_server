//! Transcode the client's legacy audio (PCM/ADPCM `.wav`, `.mp3`) to Ogg Vorbis so
//! every synced sound is an open, uniformly-decodable format (issue #32,
//! djhenry/eqoxide#226).

use std::io::Cursor;
use std::num::{NonZeroU32, NonZeroU8};

use anyhow::{anyhow, bail, ensure, Context};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};

/// Vorbis VBR quality (-0.2..=1.0). 0.4 is ~100 kbit/s stereo: transparent for game SFX.
const QUALITY: f32 = 0.4;
/// Fixed Ogg stream serial so identical input always yields identical bytes (CAS dedup).
const STREAM_SERIAL: i32 = 0x4551_4f58;
const BLOCK_FRAMES: usize = 4096;

/// Decoded PCM, one `Vec<f32>` per channel.
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: Vec<Vec<f32>>,
}

/// Remove a trailing ID3v1 tag. It is metadata, but some EQ tracks carry binary junk in it
/// that the MP3 reader would otherwise mistake for further frames.
fn strip_id3v1(bytes: &mut Vec<u8>) {
    const LEN: usize = 128;
    if let Some(start) = bytes.len().checked_sub(LEN) {
        if bytes[start..].starts_with(b"TAG") {
            bytes.truncate(start);
        }
    }
}

/// Decode a `.wav` or `.mp3` (hinted by `ext`, lowercase, no dot) into planar f32 PCM.
pub fn decode(mut bytes: Vec<u8>, ext: &str) -> anyhow::Result<Pcm> {
    if ext == "mp3" {
        strip_id3v1(&mut bytes);
    }
    let is_wave = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE");
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .context("probe")?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| anyhow!("no audio track"))?;
    let track_id = track.id;
    let declared_frames = track.codec_params.n_frames;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .context("codec")?;

    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut channels: Vec<Vec<f32>> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e).context("read packet"),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = decoder.decode(&packet).context("decode audio packet")?;
        let spec = *decoded.spec();
        sample_rate = spec.rate;
        let n = spec.channels.count();
        if channels.is_empty() {
            channels = vec![Vec::new(); n];
        } else if channels.len() != n {
            bail!("channel count changed mid-stream");
        }
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        for frame in buf.samples().chunks_exact(n) {
            for (c, s) in frame.iter().enumerate() {
                channels[c].push(*s);
            }
        }
    }
    if channels.is_empty() || channels[0].is_empty() || sample_rate == 0 {
        bail!("no decodable audio");
    }
    // The RIFF reader reports normal EOF and a short read with the same error.
    // WAV data declares a frame count. MP3 duration may be estimated instead.
    if is_wave {
        if let Some(expected) = declared_frames {
            ensure!(
                channels[0].len() as u64 >= expected,
                "truncated WAV: decoded {} of {expected} declared frame(s)",
                channels[0].len(),
            );
        }
    }
    Ok(Pcm { sample_rate, channels })
}

/// Encode planar PCM as Ogg Vorbis. Mono and stereo only (all EQ audio is).
pub fn encode_ogg(pcm: &Pcm) -> anyhow::Result<Vec<u8>> {
    let n = pcm.channels.len();
    if n == 0 || n > 2 {
        bail!("unsupported channel count {n}");
    }
    let rate = NonZeroU32::new(pcm.sample_rate).ok_or_else(|| anyhow!("zero sample rate"))?;
    let mut enc = VorbisEncoderBuilder::new_with_serial(
        rate,
        NonZeroU8::new(n as u8).unwrap(),
        Vec::new(),
        STREAM_SERIAL,
    )
    .bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr { target_quality: QUALITY })
    .build()
    .map_err(|e| anyhow!("vorbis init: {e}"))?;
    let frames = pcm.channels[0].len();
    let mut at = 0;
    while at < frames {
        let end = (at + BLOCK_FRAMES).min(frames);
        let block: Vec<&[f32]> = pcm.channels.iter().map(|c| &c[at..end]).collect();
        enc.encode_audio_block(block).map_err(|e| anyhow!("vorbis encode: {e}"))?;
        at = end;
    }
    enc.finish().map_err(|e| anyhow!("vorbis finish: {e}"))
}

/// `.wav`/`.mp3` bytes → Ogg Vorbis bytes.
pub fn transcode_to_ogg(bytes: Vec<u8>, ext: &str) -> anyhow::Result<Vec<u8>> {
    encode_ogg(&decode(bytes, ext)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal 16-bit PCM WAV of a sine tone.
    fn wav(rate: u32, ch: u16, frames: usize) -> Vec<u8> {
        let mut data = Vec::new();
        for i in 0..frames {
            let s = ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 12000.0) as i16;
            for _ in 0..ch {
                data.extend_from_slice(&s.to_le_bytes());
            }
        }
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&ch.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
        w.extend_from_slice(&(ch * 2).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(&data);
        w
    }

    #[test]
    fn wav_roundtrips_through_vorbis() {
        for ch in [1u16, 2] {
            let ogg = transcode_to_ogg(wav(22050, ch, 22050), "wav").unwrap();
            assert_eq!(&ogg[..4], b"OggS");
            let back = decode(ogg, "ogg").unwrap();
            assert_eq!(back.channels.len(), ch as usize);
            assert_eq!(back.sample_rate, 22050);
            let got = back.channels[0].len();
            assert!((got as i64 - 22050).abs() < 2048, "frames {got}");
        }
    }

    #[test]
    fn encoding_is_deterministic() {
        let a = transcode_to_ogg(wav(11025, 1, 8000), "wav").unwrap();
        let b = transcode_to_ogg(wav(11025, 1, 8000), "wav").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn wav_declaring_more_audio_than_the_stream_contains_refuses() {
        let mut source = wav(22050, 1, 10_000);
        source.truncate(44 + 6_000 * 2);
        let Err(error) = transcode_to_ogg(source, "wav") else {
            panic!("a shortened WAV must not be encoded");
        };
        assert!(format!("{error:#}").contains("truncated WAV"));
    }

    /// Silent MPEG-1 layer III frames: 128 kbit/s, 44.1 kHz, stereo.
    fn mp3(frames: usize) -> Vec<u8> {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        frame.repeat(frames)
    }

    #[test]
    fn binary_junk_in_a_trailing_id3v1_tag_is_not_decoded_as_audio() {
        let clean = decode(mp3(20), "mp3").unwrap();
        let mut tagged = mp3(20);
        let mut tag = [0u8; 128];
        tag[..3].copy_from_slice(b"TAG");
        // Two 36-byte layer I frame headers, which a layer III stream cannot contain.
        for at in [20, 56] {
            tag[at..at + 4].copy_from_slice(&[0xFF, 0xFF, 0x16, 0xCB]);
        }
        tagged.extend_from_slice(&tag);
        let got = decode(tagged, "mp3").unwrap();
        assert_eq!(got.channels, clean.channels);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        assert!(transcode_to_ogg(vec![1, 2, 3, 4, 5], "wav").is_err());
    }
}
