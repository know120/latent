use serde::Serialize;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Emitter, Runtime};
use tokio::sync::Mutex;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioSourceInfo {
    pub id: String,
    pub label: String,
    pub kind: String, // "mic" | "monitor"
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AudioCapabilities {
    pub supported: bool,
    pub pactl_available: bool,
    pub parec_available: bool,
    pub whisper_bin: Option<String>,
    pub sources: Vec<AudioSourceInfo>,
    pub note: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptChunkEvent {
    pub id: String,
    pub speaker: String,
    pub text: String,
    pub time: u64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptStatusEvent {
    pub active: bool,
    pub active_channels: Vec<String>,
    pub message: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptErrorEvent {
    pub channel: String,
    pub error: String,
}

#[derive(Clone, Debug)]
pub struct SttConfig {
    pub mode: String, // "cloud" | "local"
    pub provider: String,
    pub api_key: String,
    pub model_name: String,
    pub whisper_bin: String,
    pub whisper_model_path: String,
}

struct ChannelHandle {
    stop_flag: Arc<AtomicBool>,
    child_pid: Option<u32>,
}

pub struct AudioRecorderState {
    channels: Mutex<HashMap<String, ChannelHandle>>,
}

impl AudioRecorderState {
    pub fn new() -> Self {
        Self {
            channels: Mutex::new(HashMap::new()),
        }
    }

    pub fn kill_all_sync(&self) {
        #[cfg(target_os = "linux")]
        if let Ok(mut map) = self.channels.try_lock() {
            for (_, handle) in map.drain() {
                handle.stop_flag.store(true, Ordering::SeqCst);
                if let Some(pid) = handle.child_pid {
                    let _ = std::process::Command::new("kill")
                        .args(["-TERM", &pid.to_string()])
                        .status();
                }
            }
        }
    }
}

/// Build a valid 44-byte RIFF/WAVE header around raw signed 16-bit mono PCM bytes.
pub fn pcm_to_wav(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * (channels as u32) * (bits_per_sample as u32 / 8);
    let block_align = channels * (bits_per_sample / 8);
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&bits_per_sample.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

/// Compute normalized RMS amplitude (0.0..=1.0) of signed 16-bit little-endian PCM.
pub fn pcm_rms(pcm: &[u8]) -> f32 {
    if pcm.len() < 2 {
        return 0.0;
    }
    let samples = pcm.len() / 2;
    let mut sum_sq: f64 = 0.0;
    for chunk in pcm.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64 / 32768.0;
        sum_sq += s * s;
    }
    (sum_sq / samples as f64).sqrt() as f32
}

/// Clean common Whisper silence artifacts from local transcription output.
pub fn clean_transcript_text(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if matches!(
        lower.as_str(),
        "[blank_audio]" | "(blank audio)" | "[silence]" | "(silence)" | "[music]" | "(music)"
    ) {
        return String::new();
    }
    trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("[BLANK_AUDIO]"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse `pactl list sources short` output into friendly mic vs system-audio monitor entries.
pub fn parse_pactl_sources(stdout: &str) -> Vec<AudioSourceInfo> {
    let mut sources = Vec::new();
    for line in stdout.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let id = cols[1].trim();
        if id.is_empty() {
            continue;
        }
        let is_monitor = id.ends_with(".monitor");
        let kind = if is_monitor { "monitor" } else { "mic" };
        let clean_name = id
            .strip_suffix(".monitor")
            .unwrap_or(id)
            .replace("alsa_input.", "")
            .replace("alsa_output.", "")
            .replace('.', " ");
        let label = if is_monitor {
            format!("System audio: {}", clean_name)
        } else {
            format!("Mic: {}", clean_name)
        };
        sources.push(AudioSourceInfo {
            id: id.to_string(),
            label,
            kind: kind.to_string(),
        });
    }
    sources
}

#[cfg(target_os = "linux")]
fn command_exists(bin: &str) -> bool {
    std::process::Command::new("which")
        .arg(bin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
pub fn detect_whisper_bin() -> Option<String> {
    ["whisper-cli", "whisper-cpp", "main"]
        .iter()
        .find(|b| {
            // Avoid matching generic names unless specifically whisper-cli / whisper-cpp
            if **b == "main" {
                return false;
            }
            command_exists(b)
        })
        .map(|s| s.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn detect_whisper_bin() -> Option<String> {
    None
}

async fn emit_status<R: Runtime>(app: &AppHandle<R>, recorder: &Arc<AudioRecorderState>) {
    let mut active_channels: Vec<String> = recorder
        .channels
        .lock()
        .await
        .keys()
        .cloned()
        .collect();
    active_channels.sort();
    let active = !active_channels.is_empty();
    let message = match active_channels.len() {
        0 => Some("Stopped".to_string()),
        1 => Some(format!("Listening ({})", active_channels[0])),
        _ => Some(format!("Listening ({})", active_channels.join(" + "))),
    };
    let _ = app.emit(
        "transcript-status",
        TranscriptStatusEvent {
            active,
            active_channels,
            message,
        },
    );
}

#[cfg(target_os = "linux")]
async fn transcribe_local_whisper(
    whisper_bin: &str,
    model_path: &str,
    wav_bytes: Vec<u8>,
) -> Result<String, String> {
    use tokio::process::Command;

    if model_path.trim().is_empty() {
        return Err("Set your GGML Whisper model path in Settings for offline STT.".to_string());
    }
    if !std::path::Path::new(model_path).exists() {
        return Err(format!("Whisper model file not found: {}", model_path));
    }

    let bin = if whisper_bin.trim().is_empty() {
        detect_whisper_bin().ok_or_else(|| {
            "whisper-cli not found on PATH. Install whisper.cpp or set its binary path in Settings."
                .to_string()
        })?
    } else {
        whisper_bin.trim().to_string()
    };

    let tmp_path = std::env::temp_dir().join(format!(
        "latent-stt-{}-{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));

    std::fs::write(&tmp_path, &wav_bytes)
        .map_err(|e| format!("Failed to write temp WAV for Whisper: {}", e))?;

    let output = Command::new(&bin)
        .args(["-m", model_path, "-f"])
        .arg(&tmp_path)
        .args(["-nt", "--no-prints"])
        .output()
        .await;

    let _ = std::fs::remove_file(&tmp_path);

    let out = output.map_err(|e| format!("Failed to execute '{}': {}", bin, e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("whisper-cli failed: {}", stderr));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(clean_transcript_text(&stdout))
}

#[cfg(target_os = "linux")]
pub fn probe_audio_sources() -> AudioCapabilities {
    let pactl_available = command_exists("pactl");
    let parec_available = command_exists("parec");
    let whisper_bin = detect_whisper_bin();

    if !pactl_available || !parec_available {
        return AudioCapabilities {
            supported: true,
            pactl_available,
            parec_available,
            whisper_bin,
            sources: vec![],
            note: Some(
                "Install pulseaudio-utils (provides pactl and parec) to enable live PipeWire/PulseAudio capture on Linux."
                    .to_string(),
            ),
        };
    }

    let output = std::process::Command::new("pactl")
        .args(["list", "sources", "short"])
        .output();

    match output {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let sources = parse_pactl_sources(&stdout);
            let note = if sources.is_empty() {
                Some("No PulseAudio/PipeWire audio sources detected.".to_string())
            } else {
                None
            };
            AudioCapabilities {
                supported: true,
                pactl_available,
                parec_available,
                whisper_bin,
                sources,
                note,
            }
        }
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            AudioCapabilities {
                supported: true,
                pactl_available,
                parec_available,
                whisper_bin,
                sources: vec![],
                note: Some(format!("pactl failed: {}", stderr)),
            }
        }
        Err(e) => AudioCapabilities {
            supported: true,
            pactl_available,
            parec_available,
            whisper_bin,
            sources: vec![],
            note: Some(format!("Failed to run pactl: {}", e)),
        },
    }
}

#[cfg(not(target_os = "linux"))]
pub fn probe_audio_sources() -> AudioCapabilities {
    AudioCapabilities {
        supported: false,
        pactl_available: false,
        parec_available: false,
        whisper_bin: None,
        sources: vec![],
        note: Some("Native audio capture is currently implemented for Linux only.".to_string()),
    }
}

#[cfg(target_os = "linux")]
pub async fn start_capture_task<R: Runtime>(
    app: AppHandle<R>,
    client: reqwest::Client,
    recorder: Arc<AudioRecorderState>,
    channel: String, // "mic" | "monitor"
    source: String,
    speaker: String,
    stt: SttConfig,
    chunk_seconds: u64,
) -> Result<(), String> {
    use tokio::io::AsyncReadExt;
    use tokio::process::Command;

    if !command_exists("parec") {
        return Err(
            "parec not found. Install pulseaudio-utils (sudo apt install pulseaudio-utils)."
                .to_string(),
        );
    }

    // Replace only the same channel so mic + monitor can run simultaneously!
    stop_channel_task(&app, &recorder, &channel).await;

    let sample_rate: u32 = 16_000;
    let clamped_secs = chunk_seconds.clamp(3, 15);
    let chunk_bytes = (sample_rate as usize) * 2 * (clamped_secs as usize);

    let mut child = Command::new("parec")
        .args([
            "--format=s16le",
            "--rate=16000",
            "--channels=1",
            "--device",
            &source,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to start parec for {}: {}", channel, e))?;

    let pid = child.id();
    let Some(mut stdout) = child.stdout.take() else {
        return Err("Failed to attach to parec stdout.".to_string());
    };

    let stop = Arc::new(AtomicBool::new(false));
    recorder.channels.lock().await.insert(
        channel.clone(),
        ChannelHandle {
            stop_flag: stop.clone(),
            child_pid: pid,
        },
    );

    emit_status(&app, &recorder).await;

    let ch_name = channel.clone();
    let rec_clone = recorder.clone();
    tokio::spawn(async move {
        let mut buf = vec![0u8; chunk_bytes];
        let mut seq: u64 = 0;

        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }

            let mut filled = 0usize;
            let mut failed: Option<String> = None;

            while filled < chunk_bytes && !stop.load(Ordering::SeqCst) {
                match stdout.read(&mut buf[filled..]).await {
                    Ok(0) => {
                        failed = Some(format!("Audio stream ({}) ended unexpectedly.", ch_name));
                        break;
                    }
                    Ok(n) => filled += n,
                    Err(e) => {
                        failed = Some(format!("Audio read error ({}): {}", ch_name, e));
                        break;
                    }
                }
            }

            if stop.load(Ordering::SeqCst) {
                break;
            }

            if let Some(msg) = failed {
                let _ = app.emit(
                    "transcript-error",
                    TranscriptErrorEvent {
                        channel: ch_name.clone(),
                        error: msg,
                    },
                );
                break;
            }

            let pcm = &buf[..filled];
            // Skip near-silent chunks to save tokens/CPU and avoid hallucinations.
            if pcm_rms(pcm) < 0.008 {
                continue;
            }

            let wav = pcm_to_wav(pcm, sample_rate, 1);
            let result = if stt.mode == "local" {
                transcribe_local_whisper(&stt.whisper_bin, &stt.whisper_model_path, wav).await
            } else {
                crate::ai::transcribe_wav(&client, &stt.provider, &stt.api_key, &stt.model_name, wav)
                    .await
            };

            match result {
                Ok(text) => {
                    let cleaned = clean_transcript_text(&text);
                    if !cleaned.is_empty() {
                        seq += 1;
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        let _ = app.emit(
                            "transcript-chunk",
                            TranscriptChunkEvent {
                                id: format!("{}-{}-{}", ch_name, now_ms, seq),
                                speaker: speaker.clone(),
                                text: cleaned,
                                time: now_ms,
                            },
                        );
                    }
                }
                Err(err) => {
                    let _ = app.emit(
                        "transcript-error",
                        TranscriptErrorEvent {
                            channel: ch_name.clone(),
                            error: err,
                        },
                    );
                }
            }
        }

        let _ = child.kill().await;
        rec_clone.channels.lock().await.remove(&ch_name);
        emit_status(&app, &rec_clone).await;
    });

    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub async fn start_capture_task<R: Runtime>(
    _app: AppHandle<R>,
    _client: reqwest::Client,
    _recorder: Arc<AudioRecorderState>,
    _channel: String,
    _source: String,
    _speaker: String,
    _stt: SttConfig,
    _chunk_seconds: u64,
) -> Result<(), String> {
    Err("Native audio capture is currently implemented for Linux only.".to_string())
}

pub async fn stop_channel_task<R: Runtime>(
    app: &AppHandle<R>,
    recorder: &Arc<AudioRecorderState>,
    channel: &str,
) {
    if let Some(handle) = recorder.channels.lock().await.remove(channel) {
        handle.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(pid) = handle.child_pid {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
        }
    }
    emit_status(app, recorder).await;
}

pub async fn stop_capture_task<R: Runtime>(
    app: &AppHandle<R>,
    recorder: &Arc<AudioRecorderState>,
) {
    let drained: Vec<ChannelHandle> = recorder
        .channels
        .lock()
        .await
        .drain()
        .map(|(_, h)| h)
        .collect();
    for handle in drained {
        handle.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(pid) = handle.child_pid {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
        }
    }
    emit_status(app, recorder).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_pactl_sources_classifies_mic_and_monitor() {
        let sample = "\
0\talsa_output.pci-0000_00_1f.3.analog-stereo.monitor\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED
1\talsa_input.pci-0000_00_1f.3.analog-stereo\tPipeWire\ts32le 2ch 48000Hz\tRUNNING";
        let parsed = parse_pactl_sources(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].kind, "monitor");
        assert!(parsed[0].label.starts_with("System audio:"));
        assert_eq!(parsed[1].kind, "mic");
        assert!(parsed[1].label.starts_with("Mic:"));
    }

    #[test]
    fn pcm_to_wav_produces_valid_header() {
        let pcm = vec![0u8; 320];
        let wav = pcm_to_wav(&pcm, 16_000, 1);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + 320);
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]);
        assert_eq!(data_len, 320);
    }

    #[test]
    fn pcm_rms_detects_silence_vs_signal() {
        let silence = vec![0u8; 200];
        assert_eq!(pcm_rms(&silence), 0.0);

        let mut tone = Vec::with_capacity(200);
        for i in 0..100 {
            let sample: i16 = if i % 2 == 0 { 10_000 } else { -10_000 };
            tone.extend_from_slice(&sample.to_le_bytes());
        }
        assert!(pcm_rms(&tone) > 0.25);
    }

    #[test]
    fn clean_transcript_text_filters_whisper_silence_markers() {
        assert_eq!(clean_transcript_text("  [BLANK_AUDIO]  "), "");
        assert_eq!(clean_transcript_text("(silence)"), "");
        assert_eq!(
            clean_transcript_text("Hello team\n[BLANK_AUDIO]\nLet's start"),
            "Hello team Let's start"
        );
    }
}
