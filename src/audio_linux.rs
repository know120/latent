use crate::storage::TranscriptEntry;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::Mutex;

#[derive(Clone, Debug)]
pub struct AudioSourceInfo {
    pub id: String,
    pub label: String,
    pub kind: String, // "mic" | "monitor"
}

#[derive(Clone, Debug, Default)]
pub struct AudioCapabilities {
    pub sources: Vec<AudioSourceInfo>,
    pub whisper_bin: Option<String>,
    pub note: Option<String>,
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

#[derive(Clone, Debug)]
pub enum AudioEvent {
    Chunk(TranscriptEntry),
    Status { active_channels: Vec<String>, message: String },
    Error { channel: String, error: String },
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
        Self { channels: Mutex::new(HashMap::new()) }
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
        let clean = id
            .strip_suffix(".monitor")
            .unwrap_or(id)
            .replace("alsa_input.", "")
            .replace("alsa_output.", "")
            .replace('.', " ");
        sources.push(AudioSourceInfo {
            id: id.to_string(),
            label: clean,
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
    ["whisper-cli", "whisper-cpp"]
        .iter()
        .find(|b| command_exists(b))
        .map(|s| s.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn detect_whisper_bin() -> Option<String> {
    None
}

async fn emit_status(
    recorder: &Arc<AudioRecorderState>,
    emit: &(dyn Fn(AudioEvent) + Send + Sync),
) {
    let mut active_channels: Vec<String> = recorder.channels.lock().await.keys().cloned().collect();
    active_channels.sort();
    let message = match active_channels.len() {
        0 => "Stopped".to_string(),
        1 => format!("Listening ({})", active_channels[0]),
        _ => format!("Listening ({})", active_channels.join(" + ")),
    };
    emit(AudioEvent::Status { active_channels, message });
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
            "whisper-cli not found on PATH. Install whisper.cpp or set its path in Settings."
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
    Ok(clean_transcript_text(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(target_os = "linux")]
pub fn probe_audio_sources() -> AudioCapabilities {
    let pactl_ok = command_exists("pactl");
    let parec_ok = command_exists("parec");
    let whisper_bin = detect_whisper_bin();
    if !pactl_ok || !parec_ok {
        return AudioCapabilities {
            sources: vec![],
            whisper_bin,
            note: Some("Install pulseaudio-utils (pactl + parec) for live Linux audio capture.".to_string()),
        };
    }
    match std::process::Command::new("pactl").args(["list", "sources", "short"]).output() {
        Ok(out) if out.status.success() => {
            let sources = parse_pactl_sources(&String::from_utf8_lossy(&out.stdout));
            let note = if sources.is_empty() {
                Some("No PipeWire/PulseAudio sources detected.".to_string())
            } else {
                None
            };
            AudioCapabilities { sources, whisper_bin, note }
        }
        Ok(out) => AudioCapabilities {
            sources: vec![],
            whisper_bin,
            note: Some(format!("pactl failed: {}", String::from_utf8_lossy(&out.stderr).trim())),
        },
        Err(e) => AudioCapabilities {
            sources: vec![],
            whisper_bin,
            note: Some(format!("Failed to run pactl: {}", e)),
        },
    }
}

#[cfg(not(target_os = "linux"))]
pub fn probe_audio_sources() -> AudioCapabilities {
    AudioCapabilities {
        sources: vec![],
        whisper_bin: None,
        note: Some("Native audio capture is implemented for Linux only.".to_string()),
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
pub async fn start_capture_task(
    client: reqwest::Client,
    recorder: Arc<AudioRecorderState>,
    channel: String,
    source: String,
    speaker: String,
    stt: SttConfig,
    chunk_seconds: u64,
    emit: Arc<dyn Fn(AudioEvent) + Send + Sync>,
) -> Result<(), String> {
    use tokio::io::AsyncReadExt;
    use tokio::process::Command;

    if !command_exists("parec") {
        return Err("parec not found. Install pulseaudio-utils.".to_string());
    }

    stop_channel_task(&recorder, &channel, emit.as_ref()).await;

    let sample_rate: u32 = 16_000;
    let clamped_secs = chunk_seconds.clamp(3, 15);
    let chunk_bytes = (sample_rate as usize) * 2 * (clamped_secs as usize);

    let mut child = Command::new("parec")
        .args(["--format=s16le", "--rate=16000", "--channels=1", "--device", &source])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Failed to start parec ({}): {}", channel, e))?;

    let pid = child.id();
    let Some(mut stdout) = child.stdout.take() else {
        return Err("Failed to attach to parec stdout.".to_string());
    };

    let stop = Arc::new(AtomicBool::new(false));
    recorder.channels.lock().await.insert(
        channel.clone(),
        ChannelHandle { stop_flag: stop.clone(), child_pid: pid },
    );
    emit_status(&recorder, emit.as_ref()).await;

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
            if let Some(error) = failed {
                emit(AudioEvent::Error { channel: ch_name.clone(), error });
                break;
            }

            let pcm = &buf[..filled];
            if pcm_rms(pcm) < 0.008 {
                continue;
            }
            let wav = pcm_to_wav(pcm, sample_rate, 1);
            let res = if stt.mode == "local" {
                transcribe_local_whisper(&stt.whisper_bin, &stt.whisper_model_path, wav).await
            } else {
                crate::ai::transcribe_wav(&client, &stt.provider, &stt.api_key, &stt.model_name, wav).await
            };
            match res {
                Ok(text) => {
                    let cleaned = clean_transcript_text(&text);
                    if !cleaned.is_empty() {
                        seq += 1;
                        let time = crate::storage::now_ms();
                        emit(AudioEvent::Chunk(TranscriptEntry {
                            id: format!("{}-{}-{}", ch_name, time, seq),
                            speaker: speaker.clone(),
                            text: cleaned,
                            time,
                        }));
                    }
                }
                Err(error) => emit(AudioEvent::Error { channel: ch_name.clone(), error }),
            }
        }

        let _ = child.kill().await;
        rec_clone.channels.lock().await.remove(&ch_name);
        emit_status(&rec_clone, emit.as_ref()).await;
    });
    Ok(())
}

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
pub async fn start_capture_task(
    _client: reqwest::Client,
    _recorder: Arc<AudioRecorderState>,
    _channel: String,
    _source: String,
    _speaker: String,
    _stt: SttConfig,
    _chunk_seconds: u64,
    _emit: Arc<dyn Fn(AudioEvent) + Send + Sync>,
) -> Result<(), String> {
    Err("Native audio capture is implemented for Linux only.".to_string())
}

pub async fn stop_channel_task(
    recorder: &Arc<AudioRecorderState>,
    channel: &str,
    emit: &(dyn Fn(AudioEvent) + Send + Sync),
) {
    if let Some(handle) = recorder.channels.lock().await.remove(channel) {
        handle.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(pid) = handle.child_pid {
            let _ = std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status();
        }
    }
    emit_status(recorder, emit).await;
}

pub async fn stop_capture_task(
    recorder: &Arc<AudioRecorderState>,
    emit: &(dyn Fn(AudioEvent) + Send + Sync),
) {
    let drained: Vec<ChannelHandle> = recorder.channels.lock().await.drain().map(|(_, h)| h).collect();
    for handle in drained {
        handle.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(pid) = handle.child_pid {
            let _ = std::process::Command::new("kill").args(["-TERM", &pid.to_string()]).status();
        }
    }
    emit_status(recorder, emit).await;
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
        assert_eq!(parsed[1].kind, "mic");
    }

    #[test]
    fn pcm_to_wav_and_rms_and_clean_work() {
        let pcm = vec![0u8; 320];
        let wav = pcm_to_wav(&pcm, 16_000, 1);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(wav.len(), 364);
        assert_eq!(pcm_rms(&pcm), 0.0);
        assert_eq!(clean_transcript_text("[BLANK_AUDIO]"), "");
        assert_eq!(clean_transcript_text("Hello\n[BLANK_AUDIO]\nWorld"), "Hello World");
    }
}
