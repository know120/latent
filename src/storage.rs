use crate::secrets::{
    get_api_key as keychain_get, probe_keychain_available, set_api_key as keychain_set,
    StorageResult,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

const APP_DIR_NAME: &str = "com.latent.app";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub selected_model: String,
}

fn default_provider() -> String {
    "google".to_string()
}

fn default_opacity() -> f64 {
    1.0
}

fn default_include_transcript() -> bool {
    true
}

fn default_stt_mode() -> String {
    "cloud".to_string()
}

fn default_chunk_seconds() -> u64 {
    6
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_provider")]
    pub active_provider: String,
    #[serde(default)]
    pub providers: HashMap<String, ProviderConfig>,
    #[serde(default)]
    pub always_on_top: bool,
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default = "default_include_transcript")]
    pub include_transcript: bool,
    #[serde(default = "default_stt_mode")]
    pub stt_mode: String, // "cloud" | "local"
    #[serde(default)]
    pub whisper_model_path: String,
    #[serde(default)]
    pub whisper_bin_path: String,
    #[serde(default = "default_chunk_seconds")]
    pub chunk_seconds: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_provider: default_provider(),
            providers: Self::default_providers(),
            always_on_top: false,
            opacity: 1.0,
            system_prompt: String::new(),
            include_transcript: true,
            stt_mode: default_stt_mode(),
            whisper_model_path: String::new(),
            whisper_bin_path: String::new(),
            chunk_seconds: default_chunk_seconds(),
        }
    }
}

impl AppConfig {
    pub fn default_providers() -> HashMap<String, ProviderConfig> {
        let mut providers = HashMap::new();
        providers.insert(
            "google".to_string(),
            ProviderConfig {
                api_key: String::new(),
                selected_model: "gemini-2.5-flash".to_string(),
            },
        );
        providers.insert(
            "openai".to_string(),
            ProviderConfig {
                api_key: String::new(),
                selected_model: "gpt-4.1-mini".to_string(),
            },
        );
        providers
    }

    pub fn merge_defaults(mut self) -> Self {
        for (id, def) in Self::default_providers() {
            let entry = self.providers.entry(id).or_insert(def.clone());
            if entry.selected_model.trim().is_empty() {
                entry.selected_model = def.selected_model;
            }
        }
        if !self.providers.contains_key(&self.active_provider) {
            self.active_provider = default_provider();
        }
        if self.stt_mode != "local" {
            self.stt_mode = "cloud".to_string();
        }
        self.opacity = self.opacity.clamp(0.5, 1.0);
        self.chunk_seconds = self.chunk_seconds.clamp(3, 15);
        self
    }

    pub fn active_config(&self) -> ProviderConfig {
        self.providers
            .get(&self.active_provider)
            .cloned()
            .unwrap_or(ProviderConfig {
                api_key: String::new(),
                selected_model: "gemini-2.5-flash".to_string(),
            })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MessageEntry {
    pub role: String, // "user" | "model" | "error"
    pub text: String,
    #[serde(default)]
    pub time: u64,
    #[serde(default)]
    pub has_image: bool,
    #[serde(skip)]
    pub stream_id: Option<String>,
    #[serde(skip)]
    pub streaming: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptEntry {
    pub id: String,
    pub speaker: String, // "You" | "Others"
    pub text: String,
    #[serde(default)]
    pub time: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSession {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub transcript: Vec<TranscriptEntry>,
    #[serde(default)]
    pub messages: Vec<MessageEntry>,
}

impl MeetingSession {
    pub fn new(title: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: format!("{}-{:x}", now, now.wrapping_mul(2654435761) & 0xffff),
            title: title.into(),
            created_at: now,
            context: String::new(),
            transcript: Vec::new(),
            messages: Vec::new(),
        }
    }

    pub fn transcript_text(&self) -> String {
        self.transcript
            .iter()
            .map(|t| format!("{}: {}", t.speaker, t.text))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn to_markdown(&self) -> String {
        let mut lines = vec![format!("# {}", self.title)];
        if !self.context.trim().is_empty() {
            lines.push(String::new());
            lines.push("## Meeting Context & Notes".to_string());
            lines.push(self.context.trim().to_string());
        }
        if !self.transcript.is_empty() {
            lines.push(String::new());
            lines.push("## Transcript".to_string());
            for t in &self.transcript {
                lines.push(format!("- **{}**: {}", t.speaker, t.text));
            }
        }
        if !self.messages.is_empty() {
            lines.push(String::new());
            lines.push("## Assistant Q&A".to_string());
            for m in &self.messages {
                if m.role == "error" {
                    continue;
                }
                let who = if m.role == "user" { "You" } else { "Latent" };
                lines.push(String::new());
                lines.push(format!("### {}", who));
                if m.has_image {
                    lines.push(format!("{}\n_[Screenshot attached]_", m.text));
                } else {
                    lines.push(m.text.clone());
                }
            }
        }
        lines.join("\n")
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join(APP_DIR_NAME).join("config.json"))
}

fn sessions_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join(APP_DIR_NAME).join("sessions.json"))
}

fn write_private_file(path: &PathBuf, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, content).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn load_config() -> AppConfig {
    let mut cfg = config_path()
        .filter(|p| p.exists())
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
        .map(AppConfig::merge_defaults)
        .unwrap_or_default();

    for (provider_id, p_cfg) in cfg.providers.iter_mut() {
        if let Some(secret) = keychain_get(provider_id) {
            p_cfg.api_key = secret;
        }
    }
    cfg
}

/// Saves config and returns the active secret storage backend name.
pub fn save_config(config: &AppConfig) -> Result<&'static str, String> {
    let mut to_disk = config.clone().merge_defaults();
    let mut used_fallback = false;

    for (provider_id, p_cfg) in to_disk.providers.iter_mut() {
        match keychain_set(provider_id, &p_cfg.api_key) {
            StorageResult::Keychain => p_cfg.api_key.clear(),
            StorageResult::FileFallback => used_fallback = true,
        }
    }

    let path = config_path().ok_or_else(|| "Unable to resolve config directory".to_string())?;
    let json = serde_json::to_string_pretty(&to_disk).map_err(|e| e.to_string())?;
    write_private_file(&path, &json)?;
    Ok(if used_fallback {
        "file_fallback"
    } else {
        "keychain"
    })
}

pub fn detect_secret_storage() -> &'static str {
    if probe_keychain_available() {
        "keychain"
    } else {
        "file_fallback"
    }
}

pub fn load_sessions() -> Vec<MeetingSession> {
    sessions_path()
        .filter(|p| p.exists())
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Vec<MeetingSession>>(&s).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![MeetingSession::new("New Meeting")])
}

pub fn save_sessions(sessions: &[MeetingSession]) -> Result<(), String> {
    let path = sessions_path().ok_or_else(|| "Unable to resolve data directory".to_string())?;
    let json = serde_json::to_string_pretty(sessions).map_err(|e| e.to_string())?;
    write_private_file(&path, &json)
}
