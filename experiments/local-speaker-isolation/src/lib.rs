use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};
mod voxlock;
use std::{fs, io::Read, path::Path, time::Instant};
use zeroize::Zeroizing;

pub const RATE: usize = 16_000;
pub const MAX_SAMPLES: usize = RATE * 120;
const MIN_VERIFY: usize = RATE * 35 / 100;
const WINDOW: usize = RATE * 5 / 4;
pub const DEFAULT_THRESHOLD: f32 = 0.50;
pub const MODELS: [(&str, &str); 3] = [
    (
        "enroll.onnx",
        "5d06048c156bb8cd422d29848e6d38fb26a7b39f6f7fd92eccf2a6ed1ce003c6",
    ),
    (
        "chunk_int8.onnx",
        "df61a9d0062b0adbcf1182302b1eb8b815f15ac47ea4923e8e164c1aff64121d",
    ),
    (
        "campplus.onnx",
        "e6af4d4c444f3dab01d991bb9b7d5af98eb979e329f6c8880a19d5553561ed25",
    ),
];

pub fn threshold_valid(t: f32) -> bool {
    t.is_finite() && (0.1..=0.95).contains(&t)
}
pub fn read_wave(path: &Path, limit: usize) -> Result<Zeroizing<Vec<f32>>> {
    let reader = hound::WavReader::open(path).context("不能读取 WAV")?;
    decode_reader(reader, limit)
}
pub fn decode_wav(bytes: &[u8], limit: usize) -> Result<Zeroizing<Vec<f32>>> {
    decode_reader(hound::WavReader::new(std::io::Cursor::new(bytes))?, limit)
}
pub fn decode_pcm(bytes: &[u8], limit: usize) -> Result<Zeroizing<Vec<f32>>> {
    ensure!(
        !bytes.is_empty() && bytes.len() % 2 == 0 && bytes.len() / 2 <= limit,
        "PCM 长度无效"
    );
    Ok(Zeroizing::new(
        bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.)
            .collect(),
    ))
}
fn decode_reader<R: Read>(
    mut reader: hound::WavReader<R>,
    limit: usize,
) -> Result<Zeroizing<Vec<f32>>> {
    let s = reader.spec();
    ensure!(
        s.channels == 1
            && s.sample_rate == RATE as u32
            && s.sample_format == hound::SampleFormat::Int
            && s.bits_per_sample == 16,
        "WAV 必须为 16 kHz 单声道 16-bit PCM"
    );
    let n = reader.duration() as usize;
    ensure!(n > 0 && n <= limit, "WAV 长度超出允许范围");
    let mut out = Zeroizing::new(Vec::with_capacity(n));
    for v in reader.samples::<i16>() {
        out.push(v? as f32 / 32768.0);
    }
    ensure!(out.len() == n, "WAV 截断");
    Ok(out)
}
fn write_wave_inner<W: std::io::Write + std::io::Seek>(w: W, data: &[f32]) -> Result<()> {
    let mut writer = hound::WavWriter::new(
        w,
        hound::WavSpec {
            channels: 1,
            sample_rate: RATE as u32,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for &v in data {
        ensure!(v.is_finite(), "检测到无效模型输出");
        writer.write_sample((v * 32768.0).round().clamp(-32768.0, 32767.0) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}
pub fn atomic_wave(path: &Path, data: &[f32], replace: bool) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    write_wave_inner(file.as_file_mut(), data)?;
    file.as_file().sync_all()?;
    if replace {
        file.persist(path)?;
    } else {
        file.persist_noclobber(path)?;
    }
    Ok(())
}
fn check_profile(p: &[f32]) -> Result<()> {
    ensure!(
        (RATE * 10..=RATE * 20).contains(&p.len()),
        "请录入 10～20 秒本人清晰且连续的声音"
    );
    ensure!(
        p.chunks_exact(RATE / 10).filter(|x| rms(x) > 0.008).count() >= 35,
        "录入音量不足或有效声音过少"
    );
    Ok(())
}
pub fn enroll(source: &Path, profile: &Path) -> Result<()> {
    let p = read_wave(source, RATE * 20)?;
    save_enrollment(profile, &p)
}
pub fn save_enrollment(profile: &Path, data: &[f32]) -> Result<()> {
    check_profile(data)?;
    atomic_wave(profile, data, true)
}
pub fn verify_models(dir: &Path) -> Result<()> {
    let mut buf = [0_u8; 65536];
    for (name, expected) in MODELS {
        let mut f = fs::File::open(dir.join(name)).with_context(|| format!("缺少模型 {name}"))?;
        let mut sha = Sha256::new();
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            sha.update(&buf[..n]);
        }
        ensure!(
            format!("{:x}", sha.finalize()) == expected,
            "模型校验失败：{name}"
        );
    }
    Ok(())
}
fn rms(s: &[f32]) -> f32 {
    ((s.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / s.len().max(1) as f64).sqrt()) as f32
}
fn embedding(e: &SpeakerEmbeddingExtractor, data: &[f32]) -> Result<Option<Zeroizing<Vec<f32>>>> {
    let stream = e.create_stream().context("CAM++ 创建流失败")?;
    stream.accept_waveform(RATE as i32, data);
    stream.input_finished();
    if !e.is_ready(&stream) {
        return Ok(None);
    }
    let v = Zeroizing::new(e.compute(&stream).context("CAM++ 推理失败")?);
    ensure!(
        !v.is_empty() && v.iter().all(|x| x.is_finite()),
        "CAM++ 输出无效"
    );
    Ok(Some(v))
}
fn cosine(a: &[f32], b: &[f32]) -> Result<f32> {
    ensure!(a.len() == b.len() && !a.is_empty(), "声纹维数非法");
    let (mut ab, mut aa, mut bb) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (f64::from(x), f64::from(y));
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    let s = ab / (aa * bb).sqrt();
    ensure!(s.is_finite(), "声纹向量非法");
    Ok(s.clamp(-1., 1.) as f32)
}
fn windows(len: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..len).step_by(WINDOW).filter_map(move |i| {
        let end = (i + WINDOW).min(len);
        if i > 0 && len - i < MIN_VERIFY {
            None
        } else {
            Some((i, if len - end < MIN_VERIFY { len } else { end }))
        }
    })
}
#[derive(Debug, Serialize)]
pub struct Segment {
    pub start_ms: usize,
    pub duration_ms: usize,
    pub score: Option<f32>,
    pub accepted: bool,
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub input_ms: usize,
    pub isolated_ms: usize,
    pub accepted_ms: usize,
    pub model_setup_ms: u128,
    pub isolation_ms: u128,
    pub verify_ms: u128,
    pub threshold: f32,
    pub segments: Vec<Segment>,
}

/// Returns only VoxLock output covered by a passing CAM++ window. Errors never
/// return PCM. Hold the whole utterance until all model operations complete.
pub fn isolate(
    models: &Path,
    profile: &Path,
    input: &[f32],
    threshold: f32,
) -> Result<(Zeroizing<Vec<f32>>, Report)> {
    let voice = read_wave(profile, RATE * 20)?;
    isolate_samples(models, &voice, input, threshold)
}

pub fn isolate_samples(
    models: &Path,
    voice: &[f32],
    input: &[f32],
    threshold: f32,
) -> Result<(Zeroizing<Vec<f32>>, Report)> {
    ensure!(threshold_valid(threshold), "匹配阈值应在 0.10～0.95 之间");
    ensure!(
        !input.is_empty()
            && input.len() <= MAX_SAMPLES
            && input.iter().all(|x| x.is_finite() && x.abs() <= 1.0),
        "音频无效或超过 120 秒"
    );
    let start = Instant::now();
    check_profile(voice)?;
    verify_models(models)?;
    let guard = voxlock::VoxLock::create(models, voice)?;
    let native_path = |p: &Path| -> Result<String> {
        let s = p.to_str().context("模型路径必须是 UTF-8")?;
        ensure!(!s.contains('\0'), "模型路径非法");
        Ok(s.to_owned())
    };
    let verifier = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
        model: Some(native_path(&models.join("campplus.onnx"))?),
        num_threads: 1,
        debug: false,
        provider: Some("cpu".into()),
    })
    .context("CAM++ 加载失败")?;
    let reference_embedding = embedding(&verifier, voice)?.context("录入语音不足")?;
    let model_setup_ms = start.elapsed().as_millis();

    let begin = Instant::now();
    let mut isolated = Zeroizing::new(Vec::with_capacity(input.len()));
    for ch in input.chunks(1600) {
        guard.append(ch, &mut isolated, input.len())?;
    }
    guard.append(&[], &mut isolated, input.len())?;
    ensure!(
        isolated.len() == input.len() && isolated.iter().all(|v| v.is_finite()),
        "VoxLock 输出无效或不完整"
    );
    // Reject a model/runtime bypass (including a raw prefix). A passing speaker
    // score on raw mixed audio is NOT a substitute for extraction.
    if input
        .chunks(MIN_VERIFY)
        .zip(isolated.chunks(MIN_VERIFY))
        .any(|(a, b)| rms(a) > 0.004 && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1.0e-7))
    {
        bail!("检测到未经过分离的音频，已拒绝");
    }
    let isolation_ms = begin.elapsed().as_millis();

    let begin = Instant::now();
    let mut segments = Vec::new();
    let mut accepted = Zeroizing::new(Vec::new());
    for (a, b) in windows(isolated.len()) {
        let s = &isolated[a..b];
        let score = if s.len() < MIN_VERIFY || rms(s) < 0.003 {
            None
        } else {
            embedding(&verifier, s)?
                .map(|v| cosine(&reference_embedding, &v))
                .transpose()?
        };
        let ok = score.is_some_and(|v| v >= threshold);
        if ok {
            accepted.extend_from_slice(s);
        }
        segments.push(Segment {
            start_ms: a / 16,
            duration_ms: (b - a) / 16,
            score,
            accepted: ok,
        });
    }
    let report = Report {
        input_ms: input.len() / 16,
        isolated_ms: isolated.len() / 16,
        accepted_ms: accepted.len() / 16,
        model_setup_ms,
        isolation_ms,
        verify_ms: begin.elapsed().as_millis(),
        threshold,
        segments,
    };
    Ok((accepted, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_cover_and_do_not_overlap() {
        for n in [
            1,
            MIN_VERIFY - 1,
            MIN_VERIFY,
            WINDOW - 1,
            WINDOW,
            WINDOW + 1,
            WINDOW + MIN_VERIFY,
            WINDOW * 100 + MIN_VERIFY - 1,
        ] {
            let mut next = 0;
            for (a, b) in windows(n) {
                assert_eq!(a, next);
                assert!(a < b && b <= n);
                next = b;
            }
            assert_eq!(next, n);
        }
    }
    #[test]
    fn invalid_thresholds_and_embeddings() {
        for t in [f32::NAN, f32::INFINITY, 0.0, 0.99] {
            assert!(!threshold_valid(t));
        }
        assert!(cosine(&[0.], &[0.]).is_err());
        assert!(cosine(&[1.], &[1., 0.]).is_err());
        assert!(cosine(&[f32::NAN], &[1.]).is_err());
        assert!((cosine(&[1., 0.], &[1., 0.]).unwrap() - 1.).abs() < 1e-6);
    }
    #[test]
    fn failed_validation_has_no_audio() {
        assert!(isolate(
            Path::new("."),
            Path::new("missing.wav"),
            &[0.0; 1000],
            DEFAULT_THRESHOLD
        )
        .is_err());
        assert!(check_profile(&vec![0.; RATE * 10]).is_err());
    }
    #[test]
    fn output_does_not_replace_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        fs::write(&p, b"keep").unwrap();
        assert!(atomic_wave(&p, &[0.0], false).is_err());
        assert_eq!(fs::read(p).unwrap(), b"keep");
    }
}
