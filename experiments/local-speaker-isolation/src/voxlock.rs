// Binding to the one v2.0.3 C symbol not exposed by that release's Rust crate.
// A successful explicit enrollment is required before pushing any live audio.
use crate::RATE;
use anyhow::{ensure, Result};
use sherpa_onnx_sys as sys;
use std::{ffi::CString, path::Path, ptr, slice};

extern "C" {
    fn SherpaOnnxOnlineSpeechDenoiserSetVoiceSample(
        denoiser: *const sys::OnlineSpeechDenoiser,
        samples: *const f32,
        n: i32,
        rate: i32,
    ) -> i32;
}
pub struct VoxLock(*const sys::OnlineSpeechDenoiser);
impl VoxLock {
    pub fn create(dir: &Path, reference: &[f32]) -> Result<Self> {
        let enroll = CString::new(dir.join("enroll.onnx").as_os_str().as_encoded_bytes())?;
        let chunk = CString::new(dir.join("chunk_int8.onnx").as_os_str().as_encoded_bytes())?;
        let cfg = sys::OnlineSpeechDenoiserConfig {
            model: sys::OfflineSpeechDenoiserModelConfig {
                gtcrn: sys::OfflineSpeechDenoiserGtcrnModelConfig { model: ptr::null() },
                num_threads: 1,
                debug: 0,
                provider: c"cpu".as_ptr(),
                dpdfnet: sys::OfflineSpeechDenoiserDpdfNetModelConfig {
                    model: ptr::null(),
                    attenuation_limit_db: 0.,
                },
                // Explicit in-memory enrollment below, never feed auto-enrollment.
                voxlock: sys::OfflineSpeechDenoiserVoxLockModelConfig {
                    enroll_model: enroll.as_ptr(),
                    chunk_model: chunk.as_ptr(),
                    voice_sample: ptr::null(),
                },
            },
        };
        // SAFETY: layout is the pinned C ABI. Strings live through construction.
        let p = unsafe { sys::SherpaOnnxCreateOnlineSpeechDenoiser(&cfg) };
        ensure!(!p.is_null(), "VoxLock 加载失败");
        let this = Self(p);
        let n = i32::try_from(reference.len())?;
        // SAFETY: handle is live and pinned buffer is valid for all n samples.
        let enrolled = unsafe {
            SherpaOnnxOnlineSpeechDenoiserSetVoiceSample(p, reference.as_ptr(), n, RATE as i32)
        };
        ensure!(enrolled == 0, "VoxLock 拒绝录入，未处理听写音频");
        ensure!(
            unsafe { sys::SherpaOnnxOnlineSpeechDenoiserGetSampleRate(p) } == RATE as i32,
            "非预期的 VoxLock 采样率"
        );
        Ok(this)
    }
    pub fn append(&self, input: &[f32], dst: &mut Vec<f32>, limit: usize) -> Result<()> {
        let n = i32::try_from(input.len())?;
        // SAFETY: live handle, scratch input valid until call returns.
        let p = unsafe {
            if n > 0 {
                sys::SherpaOnnxOnlineSpeechDenoiserRun(self.0, input.as_ptr(), n, RATE as i32)
            } else {
                sys::SherpaOnnxOnlineSpeechDenoiserFlush(self.0)
            }
        };
        // C ABI returns null also for a normal empty frame. The caller checks
        // exact final sample count. Never fill any gaps with input PCM.
        if p.is_null() {
            return Ok(());
        }
        struct Output(*const sys::DenoisedAudio);
        impl Drop for Output {
            fn drop(&mut self) {
                unsafe { sys::SherpaOnnxDestroyDenoisedAudio(self.0) };
            }
        }
        let out = Output(p);
        // SAFETY: output is owned by the C API until Output drops.
        let a = unsafe { &*out.0 };
        let n = usize::try_from(a.n)?;
        ensure!(
            a.sample_rate == RATE as i32 && n <= limit.saturating_sub(dst.len()),
            "VoxLock 返回采样率或长度异常"
        );
        if n > 0 {
            ensure!(!a.samples.is_null(), "VoxLock 输出为空");
            dst.extend_from_slice(unsafe { slice::from_raw_parts(a.samples, n) });
        }
        Ok(())
    }
}
impl Drop for VoxLock {
    fn drop(&mut self) {
        unsafe { sys::SherpaOnnxDestroyOnlineSpeechDenoiser(self.0) };
    }
}
