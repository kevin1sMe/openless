use anyhow::{bail, ensure, Context, Result};
use openless_speaker_gate::*;
use std::{
    env,
    io::{self, Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

fn run() -> Result<i32> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, source, destination] if cmd == "enroll" => {
            enroll(Path::new(source), Path::new(destination))?;
            Ok(0)
        }
        [cmd, destination] if cmd == "enroll-memory" => {
            let mut bytes = Zeroizing::new(Vec::new());
            io::stdin().lock().take((RATE * 40 + 1) as u64).read_to_end(&mut bytes)?;
            save_enrollment(Path::new(destination), &decode_pcm(&bytes, RATE * 20)?)?;
            Ok(0)
        }
        [cmd, models, threshold] if cmd == "process-memory" => {
            let mut input = io::stdin().lock();
            let mut header = [0; 4];
            input.read_exact(&mut header)?;
            let n = u32::from_le_bytes(header) as usize;
            ensure!((44..=RATE * 40 + 44).contains(&n), "录入文件长度无效");
            let mut wav = Zeroizing::new(vec![0; n]);
            input.read_exact(&mut wav)?;
            let voice = decode_wav(&wav, RATE * 20)?;
            let mut pcm = Zeroizing::new(Vec::new());
            input.take((MAX_SAMPLES * 2 + 1) as u64).read_to_end(&mut pcm)?;
            let audio = decode_pcm(&pcm, MAX_SAMPLES)?;
            let (audio, _) = isolate_samples(Path::new(models), &voice, &audio,
                threshold.parse().context("阈值不是数字")?)?;
            if audio.is_empty() { return Ok(3); }
            let mut output = std::io::BufWriter::new(io::stdout().lock());
            for s in audio.iter() {
                let n = (s * 32768.).round().clamp(-32768., 32767.) as i16;
                output.write_all(&n.to_le_bytes())?;
            }
            output.flush()?;
            Ok(0)
        }
        [cmd, models] if cmd == "check-models" => {
            verify_models(Path::new(models))?;
            Ok(0)
        }
        [cmd, models, profile, input, output, threshold] if cmd == "process" => {
            let out = Path::new(output);
            ensure!(!out.try_exists()?, "输出文件已存在，请先选一个新路径");
            let samples = read_wave(Path::new(input), MAX_SAMPLES)?;
            let (audio, report) = isolate(Path::new(models), Path::new(profile), &samples,
                threshold.parse().context("阈值不是数字")?)?;
            println!("{}", serde_json::to_string(&report)?);
            if audio.is_empty() { return Ok(3); }
            atomic_wave(out, &audio, false)?;
            Ok(0)
        }
        _ => bail!("用法：enroll INPUT.wav PROFILE.wav | check-models MODELS | process MODELS PROFILE.wav INPUT.wav NEW_OUTPUT.wav THRESHOLD"),
    }
}
fn main() -> std::process::ExitCode {
    match run() {
        Ok(n) => std::process::ExitCode::from(n as u8),
        Err(e) => {
            eprintln!("{e:#}");
            std::process::ExitCode::from(2)
        }
    }
}
