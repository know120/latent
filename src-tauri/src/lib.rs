mod ai;
mod audio_linux;
mod screen_linux;
mod secrets;

use ai::{build_system_prompt, run_ai_stream, ChatMessage, StreamErrorPayload};
use audio_linux::{
    detect_whisper_bin, probe_audio_sources, start_capture_task, stop_capture_task,
    stop_channel_task, AudioCapabilities, AudioRecorderState, SttConfig,
};
use reqwest::Client as HttpClient;
use screen_linux::{capture_screen as linux_capture_screen, detect_capture_tool, ScreenCaptureResult};
use secrets::{get_api_key as keychain_get, probe_keychain_available, set_api_key as keychain_set, StorageResult};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tokio::sync::{watch, Mutex};

const SHORTCUT_STR: &str = "CmdOrCtrl+Shift+H";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfig {
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub selected_model: String,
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

fn default_provider() -> String {
    "google".to_string()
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

impl AppConfig {
    fn default_providers() -> HashMap<String, ProviderConfig> {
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

    fn merge_defaults(mut self) -> Self {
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
        self.opacity = self.opacity.clamp(0.45, 1.0);
        self.chunk_seconds = self.chunk_seconds.clamp(3, 15);
        self
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub os: String,
    pub session_type: String,
    pub shortcut: String,
    pub shortcut_registered: bool,
    pub shortcut_error: Option<String>,
    pub secret_storage: String, // "keychain" | "file_fallback"
    pub screen_capture_tool: Option<String>,
    pub whisper_bin: Option<String>,
}

pub struct AppState {
    pub http: HttpClient,
    pub active_streams: Mutex<HashMap<String, watch::Sender<bool>>>,
    pub runtime_info: Mutex<RuntimeInfo>,
    pub audio_recorder: Arc<AudioRecorderState>,
}

impl AppState {
    fn new() -> Self {
        let http = HttpClient::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| HttpClient::new());

        let os = std::env::consts::OS.to_string();
        let session_type = std::env::var("XDG_SESSION_TYPE")
            .unwrap_or_else(|_| {
                if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                    "wayland".to_string()
                } else if std::env::var_os("DISPLAY").is_some() {
                    "x11".to_string()
                } else {
                    "unknown".to_string()
                }
            })
            .to_lowercase();

        let secret_storage = if probe_keychain_available() {
            "keychain".to_string()
        } else {
            "file_fallback".to_string()
        };
        let screen_capture_tool = detect_capture_tool(&session_type).map(str::to_string);
        let whisper_bin = detect_whisper_bin();

        Self {
            http,
            active_streams: Mutex::new(HashMap::new()),
            runtime_info: Mutex::new(RuntimeInfo {
                os,
                session_type,
                shortcut: SHORTCUT_STR.to_string(),
                shortcut_registered: false,
                shortcut_error: None,
                secret_storage,
                screen_capture_tool,
                whisper_bin,
            }),
            audio_recorder: Arc::new(AudioRecorderState::new()),
        }
    }
}

fn write_private_file(path: &PathBuf, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(path, content).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o600);
        let _ = fs::set_permissions(path, perms);
    }
    Ok(())
}

fn get_config_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|d| d.join("config.json"))
        .map_err(|e| format!("Failed to resolve app config dir: {}", e))
}

fn get_sessions_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map(|d| d.join("sessions.json"))
        .map_err(|e| format!("Failed to resolve app data dir: {}", e))
}

/// Load config.json and hydrate API keys from the OS keychain when present.
fn load_config_sync<R: Runtime>(app: &AppHandle<R>) -> Result<AppConfig, String> {
    let path = get_config_path(app)?;
    let mut cfg = if !path.exists() {
        AppConfig::default()
    } else {
        let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let parsed: AppConfig = serde_json::from_str(&content).map_err(|e| e.to_string())?;
        parsed.merge_defaults()
    };

    for (provider_id, p_cfg) in cfg.providers.iter_mut() {
        if let Some(secret) = keychain_get(provider_id) {
            p_cfg.api_key = secret;
        }
    }

    Ok(cfg)
}

#[tauri::command]
async fn get_config<R: Runtime>(app: AppHandle<R>) -> Result<AppConfig, String> {
    load_config_sync(&app)
}

#[tauri::command]
async fn save_config<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    config: AppConfig,
) -> Result<bool, String> {
    let mut to_disk = config.merge_defaults();
    let mut used_fallback = false;

    // Store API keys in OS keychain when available; blank them in config.json.
    for (provider_id, p_cfg) in to_disk.providers.iter_mut() {
        match keychain_set(provider_id, &p_cfg.api_key) {
            StorageResult::Keychain => {
                p_cfg.api_key.clear();
            }
            StorageResult::FileFallback => {
                used_fallback = true;
            }
        }
    }

    let path = get_config_path(&app)?;
    let content = serde_json::to_string_pretty(&to_disk).map_err(|e| e.to_string())?;
    write_private_file(&path, &content)?;

    {
        let mut info = state.runtime_info.lock().await;
        info.secret_storage = if used_fallback {
            "file_fallback".to_string()
        } else {
            "keychain".to_string()
        };
    }

    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_always_on_top(to_disk.always_on_top);
    }
    Ok(true)
}

#[tauri::command]
async fn load_sessions<R: Runtime>(app: AppHandle<R>) -> Result<serde_json::Value, String> {
    let path = get_sessions_path(&app)?;
    if !path.exists() {
        return Ok(serde_json::json!([]));
    }
    let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;
    if value.is_array() {
        Ok(value)
    } else {
        Ok(serde_json::json!([]))
    }
}

#[tauri::command]
async fn save_sessions<R: Runtime>(
    app: AppHandle<R>,
    sessions: serde_json::Value,
) -> Result<bool, String> {
    let path = get_sessions_path(&app)?;
    let content = serde_json::to_string_pretty(&sessions).map_err(|e| e.to_string())?;
    write_private_file(&path, &content)?;
    Ok(true)
}

#[tauri::command]
async fn get_runtime_info(state: State<'_, AppState>) -> Result<RuntimeInfo, String> {
    Ok(state.runtime_info.lock().await.clone())
}

#[tauri::command]
async fn set_always_on_top<R: Runtime>(app: AppHandle<R>, enabled: bool) -> Result<bool, String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    window
        .set_always_on_top(enabled)
        .map_err(|e| e.to_string())?;
    Ok(enabled)
}

#[tauri::command]
async fn capture_screen(state: State<'_, AppState>) -> Result<ScreenCaptureResult, String> {
    let session_type = state.runtime_info.lock().await.session_type.clone();
    linux_capture_screen(&session_type).await
}

#[tauri::command]
async fn stream_ai<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    request_id: String,
    user_message: String,
    chat_history: Vec<ChatMessage>,
    meeting_context: Option<String>,
    transcript: Option<String>,
    system_prompt: Option<String>,
    image_base64: Option<String>,
    image_mime: Option<String>,
) -> Result<(), String> {
    let config = load_config_sync(&app)?;
    let provider = config.active_provider.clone();
    let p_config = config
        .providers
        .get(&provider)
        .ok_or_else(|| "Active provider not found in configuration.".to_string())?;
    let api_key = p_config.api_key.trim().to_string();
    let model_name = p_config.selected_model.trim().to_string();

    if api_key.is_empty() {
        return Err("AI not configured. Open Settings and add your API key.".to_string());
    }
    if model_name.is_empty() {
        return Err("No model selected. Pick a model in the header or Settings.".to_string());
    }

    let custom_prompt = system_prompt
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            if config.system_prompt.trim().is_empty() {
                None
            } else {
                Some(config.system_prompt.clone())
            }
        });

    let effective_transcript = if config.include_transcript {
        transcript.as_deref()
    } else {
        None
    };

    let full_system_prompt = build_system_prompt(
        custom_prompt.as_deref(),
        meeting_context.as_deref(),
        effective_transcript,
    );

    let (cancel_tx, cancel_rx) = watch::channel(false);
    state
        .active_streams
        .lock()
        .await
        .insert(request_id.clone(), cancel_tx);

    let http = state.http.clone();
    let app_clone = app.clone();
    let req_id_clone = request_id.clone();

    tokio::spawn(async move {
        let res = run_ai_stream(
            &app_clone,
            &http,
            req_id_clone.clone(),
            &provider,
            &api_key,
            &model_name,
            &full_system_prompt,
            &chat_history,
            &user_message,
            image_base64.as_deref(),
            image_mime.as_deref(),
            cancel_rx,
        )
        .await;

        if let Err(err) = res {
            let _ = app_clone.emit(
                "ai-stream-error",
                StreamErrorPayload {
                    request_id: req_id_clone.clone(),
                    error: err,
                },
            );
        }

        if let Some(st) = app_clone.try_state::<AppState>() {
            st.active_streams.lock().await.remove(&req_id_clone);
        }
    });

    Ok(())
}

#[tauri::command]
async fn cancel_ai_stream(state: State<'_, AppState>, request_id: String) -> Result<bool, String> {
    if let Some(tx) = state.active_streams.lock().await.remove(&request_id) {
        let _ = tx.send(true);
        return Ok(true);
    }
    Ok(false)
}

#[tauri::command]
async fn get_audio_sources() -> Result<AudioCapabilities, String> {
    Ok(probe_audio_sources())
}

#[tauri::command]
async fn start_audio_capture<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    channel: Option<String>,
    source: String,
    speaker: String,
    chunk_seconds: Option<u64>,
) -> Result<(), String> {
    let config = load_config_sync(&app)?;
    let provider = config.active_provider.clone();
    let p_config = config
        .providers
        .get(&provider)
        .ok_or_else(|| "Active provider not found.".to_string())?;
    let api_key = p_config.api_key.trim().to_string();
    let model_name = p_config.selected_model.trim().to_string();

    if config.stt_mode != "local" && api_key.is_empty() {
        return Err(
            "Set an API key in Settings (or switch STT mode to Local whisper-cli) before listening."
                .to_string(),
        );
    }

    let stt = SttConfig {
        mode: config.stt_mode.clone(),
        provider,
        api_key,
        model_name,
        whisper_bin: config.whisper_bin_path.clone(),
        whisper_model_path: config.whisper_model_path.clone(),
    };

    let ch = channel
        .filter(|c| c == "mic" || c == "monitor")
        .unwrap_or_else(|| {
            if source.ends_with(".monitor") {
                "monitor".to_string()
            } else {
                "mic".to_string()
            }
        });

    start_capture_task(
        app,
        state.http.clone(),
        state.audio_recorder.clone(),
        ch,
        source,
        speaker,
        stt,
        chunk_seconds.unwrap_or(config.chunk_seconds),
    )
    .await
}

#[tauri::command]
async fn stop_audio_channel<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    channel: String,
) -> Result<(), String> {
    stop_channel_task(&app, &state.audio_recorder, &channel).await;
    Ok(())
}

#[tauri::command]
async fn stop_audio_capture<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    stop_capture_task(&app, &state.audio_recorder).await;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let state = AppState::new();

    tauri::Builder::default()
        .manage(state)
        .plugin(tauri_plugin_log::Builder::default().build())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let app_handle = app.handle().clone();

            if let Ok(cfg) = load_config_sync(&app_handle) {
                if let Some(window) = app_handle.get_webview_window("main") {
                    let _ = window.set_always_on_top(cfg.always_on_top);
                }
            }

            let mut shortcut_ok = false;
            let mut shortcut_err: Option<String> = None;

            let handler_handle = app_handle.clone();
            match app.global_shortcut().on_shortcut(
                SHORTCUT_STR,
                move |_app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        if let Some(window) = handler_handle.get_webview_window("main") {
                            if window.is_visible().unwrap_or(false) {
                                let _ = window.hide();
                            } else {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                    }
                },
            ) {
                Ok(()) => match app.global_shortcut().register(SHORTCUT_STR) {
                    Ok(()) => {
                        shortcut_ok = true;
                        log::info!("Registered global shortcut {}", SHORTCUT_STR);
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        log::warn!("Failed to register global shortcut {}: {}", SHORTCUT_STR, msg);
                        shortcut_err = Some(msg);
                    }
                },
                Err(e) => {
                    let msg = e.to_string();
                    log::warn!("Failed to attach global shortcut {}: {}", SHORTCUT_STR, msg);
                    shortcut_err = Some(msg);
                }
            }

            if let Some(st) = app.try_state::<AppState>() {
                if let Ok(mut info) = st.runtime_info.try_lock() {
                    info.shortcut_registered = shortcut_ok;
                    info.shortcut_error = shortcut_err;
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            load_sessions,
            save_sessions,
            get_runtime_info,
            set_always_on_top,
            capture_screen,
            stream_ai,
            cancel_ai_stream,
            get_audio_sources,
            start_audio_capture,
            stop_audio_channel,
            stop_audio_capture,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(st) = app_handle.try_state::<AppState>() {
                    st.audio_recorder.kill_all_sync();
                }
            }
        });
}
