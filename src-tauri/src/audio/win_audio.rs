//! Native Windows Audio Session API (WASAPI) and Core Audio backends.
//!
//! - `list_input_devices_win` — enumerates active capture endpoints by endpoint ID
//!   and `PKEY_Device_FriendlyName`.
//! - `start_wasapi_capture` — shared-mode `IAudioCaptureClient` loop on a dedicated
//!   MTA thread, downmixing and resampling the mix format to 16 kHz mono `f32`.
//! - `start_wasapi_playback` — shared-mode `IAudioRenderClient` stream with bounded
//!   backpressure and `< 20 ms` cancellation checked inside the render thread.
//! - `volume_control_win` — `IAudioEndpointVolume` master volume & mute control
//!   with read-back verification.
//!
//! Zero console subprocesses, zero external audio binaries, works on Windows 10/11.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    STGM_READ,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Variant::VT_LPWSTR;

use crate::audio::capture::{
    downmix_to_mono, InputDevice, LinearResampler, AudioChunker, HighPassFilter, CHUNK_SAMPLES,
    TARGET_SAMPLE_RATE,
};

/// Balances `CoInitializeEx` on a dedicated worker thread.
struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init_mta() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.0 == 0 || hr.0 == 1 {
            Ok(Self { uninit: true })
        } else if (hr.0 as u32) == 0x8001_0106 {
            // RPC_E_CHANGED_MODE: thread already initialized as STA — safe to use COM.
            Ok(Self { uninit: false })
        } else {
            Err(format!("Failed to initialize COM audio apartment (0x{:08X})", hr.0 as u32))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn create_enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|e| format!("Failed to create Windows audio endpoint enumerator: {e}"))
}

fn wide_ptr_to_string(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe {
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        if len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
    }
}

fn endpoint_name(device: &IMMDevice) -> Option<String> {
    // PKEY_Device_FriendlyName = {a45c254e-df1c-4efd-8020-67d146a850e0}, pid 14
    let key = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let mut pv: PROPVARIANT = store.GetValue(&key).ok()?;
        let result = if pv.Anonymous.Anonymous.vt == VT_LPWSTR {
            wide_ptr_to_string(pv.Anonymous.Anonymous.Anonymous.pwszVal.0 as *const u16)
        } else {
            None
        };
        let _ = PropVariantClear(&mut pv);
        result
    }
}

fn open_capture_device(device_id: Option<&str>) -> Result<IMMDevice, String> {
    let enumerator = create_enumerator()?;
    let id = device_id.map(str::trim).filter(|s| !s.is_empty());
    if let Some(id) = id {
        let wide = HSTRING::from(id);
        if let Ok(dev) = unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) } {
            return Ok(dev);
        }
        tracing::warn!(
            target: "jarvis::capture",
            device = id,
            "selected WASAPI microphone endpoint unavailable; falling back to default"
        );
    }
    unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }
        .map_err(|e| format!("No active microphone found on this Windows PC: {e}"))
}

/// Lists active Windows capture endpoints (`id` = endpoint ID string, `name` = friendly name).
pub fn list_input_devices_win() -> Vec<InputDevice> {
    let _com = match ComGuard::init_mta() {
        Ok(g) => g,
        Err(_) => return Vec::new(),
    };
    let Ok(enumerator) = create_enumerator() else {
        return Vec::new();
    };
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    let mut out = Vec::new();
    for idx in 0..count {
        let Ok(device) = (unsafe { collection.Item(idx) }) else {
            continue;
        };
        let id = unsafe { device.GetId() }
            .ok()
            .and_then(|p| {
                let s = wide_ptr_to_string(p.0 as *const u16);
                unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
                s
            })
            .unwrap_or_default();
        let name = endpoint_name(&device).unwrap_or_else(|| "Microphone".to_string());
        if !id.is_empty() {
            out.push(InputDevice { id, name });
        }
    }
    out
}

/// Returns the friendly name of the currently active Windows default capture device (`ADR-VP-14`).
pub fn default_input_device_name_win() -> Option<String> {
    let _com = ComGuard::init_mta().ok()?;
    let enumerator = create_enumerator().ok()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) }.ok()?;
    endpoint_name(&device)
}

#[derive(Clone, Copy, Debug)]
struct MixFormat {
    sample_rate: u32,
    channels: usize,
    is_float: bool,
}

fn read_mix_format(pwfx: *const WAVEFORMATEX) -> Result<MixFormat, String> {
    if pwfx.is_null() {
        return Err("WASAPI returned a null mix format".to_string());
    }
    unsafe {
        let base = &*pwfx;
        let is_float = if base.wFormatTag == 3 {
            true
        } else if base.wFormatTag == 0xFFFE && base.cbSize >= 22 {
            let ext = &*(pwfx as *const WAVEFORMATEXTENSIBLE);
            // SubFormat GUID Data1: 1 = PCM, 3 = IEEE_FLOAT
            ext.SubFormat.data1 == 3
        } else {
            false
        };
        if base.nSamplesPerSec == 0 || base.nChannels == 0 {
            return Err("WASAPI mix format reported zero sample rate or channels".to_string());
        }
        Ok(MixFormat {
            sample_rate: base.nSamplesPerSec,
            channels: usize::from(base.nChannels),
            is_float,
        })
    }
}

pub struct WasapiCaptureHandle {
    pub join: JoinHandle<()>,
}

/// Starts native WASAPI capture on a dedicated MTA thread and blocks until the
/// device stream is open (so missing microphones fail synchronously to the caller).
pub fn start_wasapi_capture(
    input_device: Option<String>,
    stop_flag: Arc<AtomicBool>,
    tx: SyncSender<Vec<f32>>,
) -> Result<WasapiCaptureHandle, String> {
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();
    let thread_stop = Arc::clone(&stop_flag);

    let join = thread::Builder::new()
        .name("jarvis-wasapi-capture".to_string())
        .spawn(move || {
            let run = run_capture_thread(input_device, &thread_stop, &tx, &ready_tx);
            if let Err(err) = run {
                let _ = ready_tx.send(Err(err));
            }
        })
        .map_err(|e| format!("Failed to spawn WASAPI capture thread: {e}"))?;

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(WasapiCaptureHandle { join }),
        Ok(Err(err)) => {
            stop_flag.store(true, Ordering::SeqCst);
            let _ = join.join();
            Err(err)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::SeqCst);
            Err("Timed out opening the Windows microphone".to_string())
        }
    }
}

fn run_capture_thread(
    input_device: Option<String>,
    stop_flag: &Arc<AtomicBool>,
    tx: &SyncSender<Vec<f32>>,
    ready_tx: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let _com = ComGuard::init_mta()?;
    let device = open_capture_device(input_device.as_deref())?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Failed to activate WASAPI audio client: {e}"))?;
    let pwfx = unsafe { client.GetMixFormat() }
        .map_err(|e| format!("Failed to read microphone mix format: {e}"))?;
    let mix = match read_mix_format(pwfx) {
        Ok(m) => m,
        Err(err) => {
            unsafe { CoTaskMemFree(Some(pwfx as *const c_void)) };
            return Err(err);
        }
    };

    let init_res = unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 400_000, 0, pwfx, None) };
    unsafe { CoTaskMemFree(Some(pwfx as *const c_void)) };
    init_res.map_err(|e| format!("Failed to initialize microphone stream: {e}"))?;

    let capture: IAudioCaptureClient = unsafe { client.GetService() }
        .map_err(|e| format!("Failed to open WASAPI capture interface: {e}"))?;
    unsafe { client.Start() }.map_err(|e| format!("Failed to start microphone stream: {e}"))?;

    ready_tx
        .send(Ok(()))
        .map_err(|_| "Capture startup receiver dropped".to_string())?;
    tracing::info!(
        target: "jarvis::capture",
        backend = "wasapi",
        mix_rate = mix.sample_rate,
        channels = mix.channels,
        "opened native Windows WASAPI microphone stream"
    );

    let mut resampler = LinearResampler::new(mix.sample_rate, TARGET_SAMPLE_RATE);
    let mut chunker = AudioChunker::new(CHUNK_SAMPLES);
    let mut hpf = HighPassFilter::new(80.0, TARGET_SAMPLE_RATE as f32);
    let mut mono_raw = Vec::with_capacity(4096);

    while !stop_flag.load(Ordering::SeqCst) {
        let mut packet = match unsafe { capture.GetNextPacketSize() } {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(target: "jarvis::capture", error = %e, "WASAPI packet query failed (mic unplugged?)");
                break;
            }
        };
        mono_raw.clear();

        while packet > 0 && !stop_flag.load(Ordering::SeqCst) {
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            if let Err(e) =
                unsafe { capture.GetBuffer(&mut data_ptr, &mut frames, &mut flags, None, None) }
            {
                tracing::warn!(target: "jarvis::capture", error = %e, "WASAPI GetBuffer failed");
                stop_flag.store(true, Ordering::SeqCst);
                break;
            }
            let n_samples = frames as usize * mix.channels;
            if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null() {
                mono_raw.extend(std::iter::repeat(0.0_f32).take(frames as usize));
            } else if mix.is_float {
                let slice =
                    unsafe { std::slice::from_raw_parts(data_ptr as *const f32, n_samples) };
                let mono = downmix_to_mono(slice, mix.channels);
                mono_raw.extend_from_slice(&mono);
            } else {
                let slice =
                    unsafe { std::slice::from_raw_parts(data_ptr as *const i16, n_samples) };
                let floats: Vec<f32> = slice.iter().map(|&s| s as f32 / 32768.0).collect();
                let mono = downmix_to_mono(&floats, mix.channels);
                mono_raw.extend_from_slice(&mono);
            }
            let _ = unsafe { capture.ReleaseBuffer(frames) };
            packet = unsafe { capture.GetNextPacketSize() }.unwrap_or(0);
        }

        if !mono_raw.is_empty() {
            let resampled = resampler.process(&mono_raw);
            for mut frame in chunker.push(&resampled) {
                hpf.process_in_place(&mut frame);
                let _ = tx.try_send(frame);
            }
        }

        thread::sleep(Duration::from_millis(10));
    }

    unsafe {
        let _ = client.Stop();
        let _ = client.Reset();
    }
    tracing::debug!(target: "jarvis::capture", "WASAPI capture thread exited cleanly");
    Ok(())
}

/// Handle used by `PlaybackHandle` to feed mono f32 samples into WASAPI playback.
pub struct WasapiOutputHandle {
    tx: Option<SyncSender<Vec<f32>>>,
    cancel: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl WasapiOutputHandle {
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn write_samples(&mut self, samples: &[f32]) -> Result<(), String> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err("playback cancelled".to_string());
        }
        match self.tx.as_ref() {
            Some(tx) => tx
                .send(samples.to_vec())
                .map_err(|_| "WASAPI render thread closed".to_string()),
            None => Err("WASAPI playback already finished".to_string()),
        }
    }

    /// Drops the sample sender so queued audio drains naturally, then joins the render thread.
    pub fn finish(mut self) {
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.tx.take();
    }
}

/// Starts a WASAPI shared-mode render stream for mono `input_rate` PCM.
pub fn start_wasapi_playback(input_rate: u32) -> Result<WasapiOutputHandle, String> {
    let (tx, rx) = sync_channel::<Vec<f32>>(8);
    let cancel = Arc::new(AtomicBool::new(false));
    let thread_cancel = Arc::clone(&cancel);
    let (ready_tx, ready_rx) = channel::<Result<(), String>>();

    let join = thread::Builder::new()
        .name("jarvis-wasapi-render".to_string())
        .spawn(move || {
            let run = run_playback_thread(input_rate, rx, &thread_cancel, &ready_tx);
            if let Err(err) = run {
                let _ = ready_tx.send(Err(err));
            }
        })
        .map_err(|e| format!("Failed to spawn WASAPI playback thread: {e}"))?;

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(WasapiOutputHandle {
            tx: Some(tx),
            cancel,
            join: Some(join),
        }),
        Ok(Err(err)) => {
            cancel.store(true, Ordering::SeqCst);
            let _ = join.join();
            Err(err)
        }
        Err(_) => {
            cancel.store(true, Ordering::SeqCst);
            Err("Timed out opening Windows audio output".to_string())
        }
    }
}

fn write_interleaved_frames(
    ptr: *mut u8,
    frames: usize,
    channels: usize,
    samples: &[f32],
    is_float: bool,
) {
    unsafe {
        if is_float {
            let out = std::slice::from_raw_parts_mut(ptr as *mut f32, frames * channels);
            for (frame_idx, &s) in samples.iter().take(frames).enumerate() {
                let v = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 };
                for ch in 0..channels {
                    out[frame_idx * channels + ch] = v;
                }
            }
        } else {
            let out = std::slice::from_raw_parts_mut(ptr as *mut i16, frames * channels);
            for (frame_idx, &s) in samples.iter().take(frames).enumerate() {
                let v = if s.is_finite() {
                    (s.clamp(-1.0, 1.0) * 32767.0) as i16
                } else {
                    0
                };
                for ch in 0..channels {
                    out[frame_idx * channels + ch] = v;
                }
            }
        }
    }
}

fn run_playback_thread(
    input_rate: u32,
    rx: Receiver<Vec<f32>>,
    cancel: &Arc<AtomicBool>,
    ready_tx: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let _com = ComGuard::init_mta()?;
    let enumerator = create_enumerator()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| format!("No active audio output device found on this Windows PC: {e}"))?;
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Failed to activate WASAPI render client: {e}"))?;
    let pwfx = unsafe { client.GetMixFormat() }
        .map_err(|e| format!("Failed to read speaker mix format: {e}"))?;
    let mix = match read_mix_format(pwfx) {
        Ok(m) => m,
        Err(err) => {
            unsafe { CoTaskMemFree(Some(pwfx as *const c_void)) };
            return Err(err);
        }
    };

    let init_res = unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 400_000, 0, pwfx, None) };
    unsafe { CoTaskMemFree(Some(pwfx as *const c_void)) };
    init_res.map_err(|e| format!("Failed to initialize speaker output: {e}"))?;

    let render: IAudioRenderClient = unsafe { client.GetService() }
        .map_err(|e| format!("Failed to open WASAPI render interface: {e}"))?;
    let buffer_frames = unsafe { client.GetBufferSize() }
        .map_err(|e| format!("Failed to query speaker buffer size: {e}"))?
        .max(256);

    unsafe { client.Start() }.map_err(|e| format!("Failed to start speaker output: {e}"))?;
    ready_tx
        .send(Ok(()))
        .map_err(|_| "Playback startup receiver dropped".to_string())?;

    let mut resampler = LinearResampler::new(input_rate, mix.sample_rate);
    let mut pending: Vec<f32> = Vec::with_capacity(8192);
    let mut pending_pos: usize = 0;

    // Pump ready frames into the WASAPI buffer whenever padding allows. Returns false if cancelled.
    let pump = |pending: &mut Vec<f32>,
                pending_pos: &mut usize|
     -> Result<bool, String> {
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Ok(false);
            }
            if *pending_pos >= pending.len() {
                pending.clear();
                *pending_pos = 0;
                return Ok(true);
            }
            let padding = unsafe { client.GetCurrentPadding() }
                .map_err(|e| format!("WASAPI GetCurrentPadding failed: {e}"))?;
            let avail = buffer_frames.saturating_sub(padding) as usize;
            if avail == 0 {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            let remaining_frames = (pending.len() - *pending_pos) / 1;
            let frames_to_write = remaining_frames.min(avail);
            if frames_to_write == 0 {
                return Ok(true);
            }
            let ptr = unsafe { render.GetBuffer(frames_to_write as u32) }
                .map_err(|e| format!("WASAPI render GetBuffer failed: {e}"))?;
            write_interleaved_frames(
                ptr,
                frames_to_write,
                mix.channels,
                &pending[*pending_pos..*pending_pos + frames_to_write],
                mix.is_float,
            );
            unsafe { render.ReleaseBuffer(frames_to_write as u32, 0) }
                .map_err(|e| format!("WASAPI ReleaseBuffer failed: {e}"))?;
            *pending_pos += frames_to_write;
            if *pending_pos >= pending.len() {
                pending.clear();
                *pending_pos = 0;
                return Ok(true);
            }
        }
    };

    // Consume channel messages until sender disconnects (natural drain) or cancelled.
    while !cancel.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(samples) => {
                let converted = resampler.process(&samples);
                pending.extend_from_slice(&converted);
                if !pump(&mut pending, &mut pending_pos)? {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // Keep draining any residual pending frames while waiting for next sentence.
                if !pump(&mut pending, &mut pending_pos)? {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                // Flush the linear resampler tail (half-step silence).
                let tail = resampler.flush();
                pending.extend_from_slice(&tail);
                if !pump(&mut pending, &mut pending_pos)? {
                    break;
                }
                break;
            }
        }
    }

    if !cancel.load(Ordering::SeqCst) {
        // Wait for hardware buffer to drain so SpeechFinished fires when audio actually ends.
        let drain_deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < drain_deadline && !cancel.load(Ordering::SeqCst) {
            let padding = unsafe { client.GetCurrentPadding() }.unwrap_or(0);
            if padding == 0 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    unsafe {
        let _ = client.Stop();
        let _ = client.Reset();
    }
    Ok(())
}

/// Adjusts the Windows master output volume via Core Audio `IAudioEndpointVolume`,
/// reading back the applied value so spoken summaries report the real level (`FR-13`).
pub fn volume_control_win(action: &str, percent: Option<u8>) -> Result<String, String> {
    let _com = ComGuard::init_mta()?;
    let enumerator = create_enumerator()?;
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .map_err(|e| format!("Could not find Windows audio output device: {e}"))?;
    let vol: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }
        .map_err(|e| format!("Could not open Windows volume endpoint: {e}"))?;

    let act = action.trim().to_ascii_lowercase();
    unsafe {
        match act.as_str() {
            "up" | "increase" => {
                let step = f32::from(percent.unwrap_or(10).clamp(1, 50)) / 100.0;
                let cur = vol
                    .GetMasterVolumeLevelScalar()
                    .map_err(|e| format!("Could not read current volume: {e}"))?;
                let next = (cur + step).clamp(0.0, 1.0);
                vol.SetMasterVolumeLevelScalar(next, std::ptr::null())
                    .map_err(|e| format!("Failed to raise volume: {e}"))?;
                let after = vol.GetMasterVolumeLevelScalar().unwrap_or(next);
                Ok(format!("Raised volume to {}%", (after * 100.0).round() as u32))
            }
            "down" | "decrease" => {
                let step = f32::from(percent.unwrap_or(10).clamp(1, 50)) / 100.0;
                let cur = vol
                    .GetMasterVolumeLevelScalar()
                    .map_err(|e| format!("Could not read current volume: {e}"))?;
                let next = (cur - step).clamp(0.0, 1.0);
                vol.SetMasterVolumeLevelScalar(next, std::ptr::null())
                    .map_err(|e| format!("Failed to lower volume: {e}"))?;
                let after = vol.GetMasterVolumeLevelScalar().unwrap_or(next);
                Ok(format!("Lowered volume to {}%", (after * 100.0).round() as u32))
            }
            "mute" => {
                vol.SetMute(true, std::ptr::null())
                    .map_err(|e| format!("Failed to mute audio: {e}"))?;
                let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(true);
                if muted {
                    Ok("Muted audio".to_string())
                } else {
                    Err("Audio mute did not take effect".to_string())
                }
            }
            "unmute" => {
                vol.SetMute(false, std::ptr::null())
                    .map_err(|e| format!("Failed to unmute audio: {e}"))?;
                let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                if !muted {
                    Ok("Unmuted audio".to_string())
                } else {
                    Err("Audio unmute did not take effect".to_string())
                }
            }
            "set" => {
                let val = f32::from(percent.unwrap_or(50).min(100)) / 100.0;
                vol.SetMasterVolumeLevelScalar(val, std::ptr::null())
                    .map_err(|e| format!("Failed to set volume: {e}"))?;
                let after = vol.GetMasterVolumeLevelScalar().unwrap_or(val);
                Ok(format!("Set volume to {}%", (after * 100.0).round() as u32))
            }
            _ => Err(format!("Unsupported volume action '{action}'")),
        }
    }
}
