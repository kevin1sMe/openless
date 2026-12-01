//! Experimental macOS push-to-talk gate. No raw passthrough in protected mode.
use crate::recorder::{warm_capture_hub, AudioConsumer, Recorder};
use anyhow::{bail, ensure, Context, Result};
use openless_core::{
    BackendError, BackendErrorCode, DictationAudioSource, DictationContext, DictationOutputTarget,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Runtime};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 120 * 32_000;
const ENROLL_BYTES: usize = 15 * 32_000;
static STATE: Mutex<u64> = Mutex::new(0);

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    enabled: bool,
    threshold: f32,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            threshold: 0.50,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    config: Config,
    enrolled: bool,
    assets_present: bool,
}

#[derive(Clone)]
pub struct GatePlan {
    root: PathBuf,
    assets: PathBuf,
    config: Config,
    generation: u64,
}

fn root() -> Result<PathBuf> {
    Ok(crate::persistence::data_dir()?.join("speaker-isolation"))
}
fn assets<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf> {
    Ok(app.path().resource_dir()?.join("speaker-gate"))
}
fn load(root: &Path) -> Result<Config> {
    let cfg: Config = match fs::read(root.join("config.json")) {
        Ok(b) => serde_json::from_slice(&b).context("声纹设置损坏，已暂停录音")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(e) => return Err(e.into()),
    };
    ensure!((0.1..=0.95).contains(&cfg.threshold), "声纹阈值无效");
    Ok(cfg)
}
fn status<R: Runtime>(app: &AppHandle<R>, p: &Path, config: Config) -> Result<Status> {
    let assets = assets(app)?;
    Ok(Status {
        config,
        enrolled: p.join("profile.wav").is_file(),
        assets_present: [
            "openless-speaker-gate",
            "enroll.onnx",
            "chunk_int8.onnx",
            "campplus.onnx",
        ]
        .iter()
        .all(|name| assets.join(name).is_file()),
    })
}
fn init_root(p: &Path) -> Result<()> {
    fs::create_dir_all(p)?;
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(0o700))?;
    Ok(())
}
fn save(p: &Path, cfg: Config) -> Result<()> {
    init_root(p)?;
    let mut f = tempfile::NamedTempFile::new_in(p)?;
    f.write_all(&serde_json::to_vec(&cfg)?)?;
    f.as_file().sync_all()?;
    f.persist(p.join("config.json"))?;
    Ok(())
}
fn rendered_error(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub fn speaker_gate_status<R: Runtime>(app: AppHandle<R>) -> Result<Status, String> {
    let _guard = STATE.lock();
    (|| {
        let p = root()?;
        status(&app, &p, load(&p)?)
    })()
    .map_err(rendered_error)
}
#[tauri::command]
pub fn speaker_gate_configure<R: Runtime>(
    app: AppHandle<R>,
    config: Config,
) -> Result<Status, String> {
    let mut g = STATE.lock();
    (|| {
        ensure!(
            (0.1..=0.95).contains(&config.threshold),
            "请输入 0.10～0.95"
        );
        let p = root()?;
        let current = status(&app, &p, config)?;
        if config.enabled {
            ensure!(
                current.enrolled && current.assets_present,
                "先录入声纹并准备模型"
            );
        }
        save(&p, config)?;
        *g = g.wrapping_add(1);
        Ok(current)
    })()
    .map_err(rendered_error)
}
#[tauri::command]
pub fn speaker_gate_delete<R: Runtime>(app: AppHandle<R>) -> Result<Status, String> {
    let mut g = STATE.lock();
    (|| {
        let p = root()?;
        match fs::remove_file(p.join("profile.wav")) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        *g = g.wrapping_add(1);
        // Do not disable protection as a side effect of deletion.
        status(&app, &p, load(&p)?)
    })()
    .map_err(rendered_error)
}
#[tauri::command]
pub async fn speaker_gate_record_profile<R: Runtime>(app: AppHandle<R>) -> Result<Status, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = root()?;
        let models = assets(&app)?;
        ensure!(
            models.join("openless-speaker-gate").is_file(),
            "缺少本地声纹组件"
        );
        let generation = *STATE.lock();
        let mic_monitor = app.state::<crate::commands::MicrophoneMonitorState>();
        let _operation = mic_monitor.operation.lock();
        if let Some(preview) = mic_monitor.recorder.lock().take() {
            preview.stop();
        }
        let hub = warm_capture_hub();
        hub.end_preview();
        hub.begin_cold_capture_and_suspend()
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        struct Lease(Arc<crate::recorder::WarmCaptureHub>);
        impl Drop for Lease {
            fn drop(&mut self) {
                self.0.end_cold_capture();
                self.0.resume_after_cold_capture();
            }
        }
        let lease = Lease(hub);
        let capture = Arc::new(BoundedPcm::new(ENROLL_BYTES, false));
        let (recorder, errors, _) = Recorder::start(None, capture.clone(), Arc::new(|_| {}), None)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let deadline = Instant::now() + Duration::from_secs(16);
        let mut fault = None;
        while capture.count() < ENROLL_BYTES && Instant::now() < deadline {
            if let Ok(e) = errors.recv_timeout(Duration::from_millis(50)) {
                fault = Some(e.to_string());
                break;
            }
        }
        recorder.stop();
        drop(lease);
        drop(_operation);
        ensure!(fault.is_none(), "录入麦克风出现错误");
        let pcm = capture.take()?;
        ensure!(pcm.len() >= 10 * 32_000, "录入不足 10 秒");
        let mut g = STATE.lock();
        ensure!(*g == generation, "设置已经变更，请重新录入");
        init_root(&p)?;
        let profile = p.join("profile.wav");
        let mut cmd = helper(&models);
        cmd.arg("enroll-memory").arg(profile);
        ensure!(
            run_exchange(cmd, &[&pcm], 0)?.0.success(),
            "录入无效，请在安静环境单独讲话后重试"
        );
        *g = g.wrapping_add(1);
        status(&app, &p, load(&p)?)
    })
    .await
    .map_err(|_| "录入任务中断".to_string())?
    .map_err(rendered_error)
}
fn helper(assets: &Path) -> Command {
    let mut cmd = Command::new(assets.join("openless-speaker-gate"));
    for (var, _) in std::env::vars_os() {
        if var.to_string_lossy().starts_with("DYLD_") {
            cmd.env_remove(var);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
fn run_exchange(
    mut cmd: Command,
    input: &[&[u8]],
    max_output: usize,
) -> Result<(std::process::ExitStatus, Zeroizing<Vec<u8>>)> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("不能启动本地声纹组件")?;
    let mut stdin = child.stdin.take().context("缺少声纹组件输入管道")?;
    let stdout = child.stdout.take().context("缺少声纹组件输出管道")?;
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || -> std::io::Result<()> {
            for b in input {
                stdin.write_all(b)?;
            }
            Ok(())
        });
        let reader = scope.spawn(move || -> std::io::Result<_> {
            let mut out = Zeroizing::new(Vec::with_capacity(max_output));
            stdout.take(max_output as u64 + 1).read_to_end(&mut out)?;
            Ok(out)
        });
        let deadline = Instant::now() + Duration::from_secs(45);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                x => {
                    let _ = child.kill();
                    let _ = child.wait();
                    x?;
                    bail!("声纹处理超时");
                }
            }
        };
        let written = writer
            .join()
            .map_err(|_| anyhow::anyhow!("声纹输入任务中断"))?;
        let out = reader
            .join()
            .map_err(|_| anyhow::anyhow!("声纹输出任务中断"))??;
        if status.success() {
            written?;
        }
        ensure!(out.len() <= max_output, "声纹组件输出过长");
        Ok((status, out))
    })
}

impl GatePlan {
    pub fn for_context(
        app: Option<AppHandle>,
        context: &DictationContext,
    ) -> Result<Option<Self>, BackendError> {
        (|| {
            let p = root()?;
            let g = STATE.lock();
            let config = load(&p)?;
            if !config.enabled {
                return Ok(None);
            }
            ensure!(
                context.audio_source == DictationAudioSource::Microphone
                    && context.output_target == DictationOutputTarget::ForegroundApp
                    && !context.recording.archive_required,
                "声纹隔离实验版仅支持普通麦克风听写"
            );
            ensure!(
                context.recording.transcribe_after_stop,
                "请在麦克风设置中开启稳定模式；声纹隔离不会放行原音"
            );
            let app = app.context("应用未就绪")?;
            let status = status(&app, &p, config)?;
            ensure!(
                status.enrolled && status.assets_present,
                "缺少声纹录入或本地模型，已停止听写"
            );
            Ok(Some(Self {
                root: p,
                assets: assets(&app)?,
                config,
                generation: *g,
            }))
        })()
        .map_err(|e| BackendError::new(BackendErrorCode::InvalidState, rendered_error(e)))
    }

    pub fn finish(
        self,
        capture: Arc<BoundedPcm>,
        consumer: Arc<dyn openless_core::AudioConsumer>,
    ) -> Result<(), BackendError> {
        (|| {
            let pcm = capture.take()?;
            ensure!(!pcm.is_empty(), "没有可验证的录音");
            let mut wav = Zeroizing::new(Vec::new());
            {
                let g = STATE.lock();
                ensure!(*g == self.generation, "声纹设置已变更，本段已丢弃");
                fs::File::open(self.root.join("profile.wav"))?
                    .take(640_045)
                    .read_to_end(&mut wav)?;
                ensure!((44..=640_044).contains(&wav.len()), "录入文件长度无效");
            }
            let header = (wav.len() as u32).to_le_bytes();
            let mut cmd = helper(&self.assets);
            cmd.arg("process-memory")
                .arg(&self.assets)
                .arg(self.config.threshold.to_string());
            let (outcome, accepted) = run_exchange(cmd, &[&header, &wav, &pcm], pcm.len())?;
            if outcome.code() == Some(3) {
                bail!("没有通过声纹验证的语音");
            }
            ensure!(outcome.success(), "本地声纹处理失败，未发送音频");
            ensure!(
                !accepted.is_empty() && accepted.len() % 2 == 0,
                "声纹组件输出格式异常"
            );
            let g = STATE.lock();
            ensure!(*g == self.generation, "声纹设置已变更，本段已丢弃");
            for chunk in accepted.chunks(3200) {
                consumer.consume_pcm_chunk(chunk);
            }
            Ok(())
        })()
        .map_err(|e| BackendError::new(BackendErrorCode::InvalidState, rendered_error(e)))
    }
}
pub struct BoundedPcm {
    inner: Mutex<(Zeroizing<Vec<u8>>, bool)>,
    limit: usize,
    reject_overflow: bool,
}
impl BoundedPcm {
    fn new(limit: usize, reject_overflow: bool) -> Self {
        Self {
            inner: Mutex::new((Zeroizing::new(Vec::with_capacity(limit)), false)),
            limit,
            reject_overflow,
        }
    }
    pub fn dictation() -> Self {
        Self::new(MAX_BYTES, true)
    }
    fn count(&self) -> usize {
        self.inner.lock().0.len()
    }
    fn take(&self) -> Result<Zeroizing<Vec<u8>>> {
        let mut s = self.inner.lock();
        ensure!(!s.1, "录音格式异常或超过 120 秒，未发送音频");
        Ok(std::mem::replace(&mut s.0, Zeroizing::new(Vec::new())))
    }
}
impl AudioConsumer for BoundedPcm {
    fn consume_pcm_chunk(&self, data: &[u8]) {
        let mut s = self.inner.lock();
        if s.1 {
            return;
        }
        let remain = self.limit - s.0.len();
        if data.len() % 2 != 0 || (self.reject_overflow && data.len() > remain) {
            s.1 = true;
            return;
        }
        s.0.extend_from_slice(&data[..data.len().min(remain)]);
    }
}
