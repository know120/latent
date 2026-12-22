use crate::ai::{build_system_prompt, run_ai_stream, ChatMessage};
use crate::audio_linux::{
    detect_whisper_bin, probe_audio_sources, start_capture_task, stop_capture_task,
    stop_channel_task, AudioCapabilities, AudioEvent, AudioRecorderState, SttConfig,
};
use crate::screen_linux::{capture_screen as linux_capture_screen, detect_capture_tool, ScreenCaptureResult};
use crate::storage::{
    detect_secret_storage, load_config, load_sessions, now_ms, save_config, save_sessions,
    AppConfig, MeetingSession, MessageEntry, TranscriptEntry,
};
use reqwest::Client as HttpClient;
use rune::{TextEdit, Tx, Waker};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

pub const GOOGLE_MODELS: &[(&str, &str)] = &[
    ("gemini-2.5-flash", "Gemini 2.5 Flash (Fast)"),
    ("gemini-2.5-pro", "Gemini 2.5 Pro"),
    ("gemini-2.0-flash", "Gemini 2.0 Flash"),
];

pub const OPENAI_MODELS: &[(&str, &str)] = &[
    ("gpt-4.1-mini", "GPT-4.1 mini (Fast)"),
    ("gpt-4.1", "GPT-4.1"),
    ("gpt-4o-mini", "GPT-4o mini"),
    ("gpt-4o", "GPT-4o"),
    ("o3-mini", "o3-mini"),
];

pub const MEETING_QUICK_ACTIONS: &[(&str, &str, &str)] = &[
    (
        "reply",
        "Suggest a reply",
        "Based on the meeting so far, give me 2 concise, natural ways to respond right now.",
    ),
    (
        "ask",
        "What should I ask?",
        "Suggest 3 sharp, relevant follow-up questions I could ask right now.",
    ),
    (
        "summarize",
        "Summarize so far",
        "Give a crisp bullet summary of the key points and decisions discussed so far.",
    ),
    (
        "explain",
        "Explain last point",
        "Briefly explain the most recent technical term or concept raised in plain English.",
    ),
    (
        "actions",
        "Action items",
        "List concrete action items, owners (if mentioned), and open questions from this meeting.",
    ),
];

pub fn models_for(provider: &str) -> &'static [(&'static str, &'static str)] {
    if provider == "openai" {
        OPENAI_MODELS
    } else {
        GOOGLE_MODELS
    }
}

pub enum AppEvent {
    StreamChunk { request_id: String, delta: String },
    StreamDone { request_id: String },
    StreamError { request_id: String, error: String },
    Audio(AudioEvent),
    ScreenCaptured(ScreenCaptureResult),
    ScreenError(String),
}

#[derive(Clone, Debug)]
pub struct RuntimeInfo {
    pub os: String,
    pub session_type: String,
    pub shortcut: String,
    pub shortcut_error: Option<String>,
    pub secret_storage: String,
    pub screen_capture_tool: Option<String>,
    pub whisper_bin: Option<String>,
}

impl RuntimeInfo {
    pub fn detect() -> Self {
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

        Self {
            screen_capture_tool: detect_capture_tool(&session_type).map(str::to_string),
            whisper_bin: detect_whisper_bin(),
            secret_storage: detect_secret_storage().to_string(),
            os,
            session_type,
            shortcut: "Ctrl+Shift+H".to_string(),
            shortcut_error: None,
        }
    }
}

pub struct Backend {
    rt: tokio::runtime::Runtime,
    http: HttpClient,
    active_streams: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    pub audio_recorder: Arc<AudioRecorderState>,
    tx: mpsc::UnboundedSender<AppEvent>,
    waker: Arc<Mutex<Option<Waker>>>,
}

impl Backend {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<AppEvent>) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("failed to start tokio runtime");
        let http = HttpClient::builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| HttpClient::new());
        let (tx, rx) = mpsc::unbounded_channel();
        (
            Self {
                rt,
                http,
                active_streams: Arc::new(Mutex::new(HashMap::new())),
                audio_recorder: Arc::new(AudioRecorderState::new()),
                tx,
                waker: Arc::new(Mutex::new(None)),
            },
            rx,
        )
    }

    pub fn set_waker(&self, waker: Waker) {
        if let Ok(mut guard) = self.waker.lock() {
            *guard = Some(waker);
        }
    }

    fn make_emitter(&self) -> Arc<dyn Fn(AudioEvent) + Send + Sync> {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        Arc::new(move |ev: AudioEvent| {
            let _ = tx.send(AppEvent::Audio(ev));
            if let Ok(guard) = waker.lock() {
                if let Some(w) = guard.as_ref() {
                    w();
                }
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_stream(
        &self,
        request_id: String,
        provider: String,
        api_key: String,
        model_name: String,
        system_prompt: String,
        history: Vec<ChatMessage>,
        user_message: String,
        image_base64: Option<String>,
        image_mime: Option<String>,
    ) {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        if let Ok(mut map) = self.active_streams.lock() {
            map.insert(request_id.clone(), cancel_tx);
        }

        let http = self.http.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        let streams = self.active_streams.clone();
        let req_id = request_id.clone();

        let notify = move |ev: AppEvent| {
            let _ = tx.send(ev);
            if let Ok(guard) = waker.lock() {
                if let Some(w) = guard.as_ref() {
                    w();
                }
            }
        };

        self.rt.spawn(async move {
            let res = run_ai_stream(
                &http,
                &provider,
                &api_key,
                &model_name,
                &system_prompt,
                &history,
                &user_message,
                image_base64.as_deref(),
                image_mime.as_deref(),
                cancel_rx,
                |delta| {
                    notify(AppEvent::StreamChunk {
                        request_id: req_id.clone(),
                        delta,
                    });
                },
            )
            .await;

            match res {
                Ok(()) => notify(AppEvent::StreamDone {
                    request_id: req_id.clone(),
                }),
                Err(error) => notify(AppEvent::StreamError {
                    request_id: req_id.clone(),
                    error,
                }),
            }

            if let Ok(mut map) = streams.lock() {
                map.remove(&req_id);
            }
        });
    }

    pub fn cancel_stream(&self, request_id: &str) {
        if let Ok(mut map) = self.active_streams.lock() {
            if let Some(tx) = map.remove(request_id) {
                let _ = tx.send(true);
            }
        }
    }

    pub fn start_audio_channel(
        &self,
        channel: String,
        source: String,
        speaker: String,
        stt: SttConfig,
        chunk_seconds: u64,
    ) {
        let http = self.http.clone();
        let rec = self.audio_recorder.clone();
        let emit = self.make_emitter();
        let err_emit = emit.clone();
        let ch = channel.clone();

        self.rt.spawn(async move {
            if let Err(error) =
                start_capture_task(http, rec, ch.clone(), source, speaker, stt, chunk_seconds, emit)
                    .await
            {
                err_emit(AudioEvent::Error { channel: ch, error });
            }
        });
    }

    pub fn stop_audio_channel(&self, channel: String) {
        let rec = self.audio_recorder.clone();
        let emit = self.make_emitter();
        self.rt.spawn(async move {
            stop_channel_task(&rec, &channel, emit.as_ref()).await;
        });
    }

    pub fn stop_all_audio(&self) {
        let rec = self.audio_recorder.clone();
        let emit = self.make_emitter();
        self.rt.spawn(async move {
            stop_capture_task(&rec, emit.as_ref()).await;
        });
    }

    pub fn capture_screen(&self, session_type: String) {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.rt.spawn(async move {
            let ev = match linux_capture_screen(&session_type).await {
                Ok(res) => AppEvent::ScreenCaptured(res),
                Err(err) => AppEvent::ScreenError(err),
            };
            let _ = tx.send(ev);
            if let Ok(guard) = waker.lock() {
                if let Some(w) = guard.as_ref() {
                    w();
                }
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerTab {
    Transcript,
    Context,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMenu {
    Provider,
    Model,
    MonitorSource,
    MicSource,
    ManualSpeaker,
    SetupProvider,
    SetupSttMode,
}

pub struct LatentState {
    pub config: AppConfig,
    pub runtime: RuntimeInfo,
    pub sessions: Vec<MeetingSession>,
    pub active_session_idx: usize,

    pub sidebar_open: bool,
    pub drawer_open: bool,
    pub drawer_tab: DrawerTab,
    pub settings_open: bool,
    pub open_menu: Option<OpenMenu>,

    // Live UI editors
    pub composer: TextEdit,
    pub context_edit: TextEdit,
    pub manual_line: TextEdit,
    pub manual_speaker: String,

    // Settings editors
    pub setup_provider: String,
    pub setup_api_key: TextEdit,
    pub setup_show_key: bool,
    pub setup_custom_model: TextEdit,
    pub setup_system_prompt: TextEdit,
    pub setup_stt_mode: String,
    pub setup_whisper_model: TextEdit,
    pub setup_whisper_bin: TextEdit,
    pub setup_chunk_seconds: u64,
    pub settings_error: Option<String>,

    // Streaming
    pub active_stream_id: Option<String>,
    pub active_stream_session_id: Option<String>,

    // Screen capture
    pub attached_image: Option<ScreenCaptureResult>,
    pub capturing_screen: bool,

    // Linux dual-stream audio
    pub audio_caps: AudioCapabilities,
    pub selected_monitor: String,
    pub selected_mic: String,
    pub active_channels: Vec<String>,
    pub audio_status: String,
    pub audio_error: String,

    pub export_feedback: bool,
    pub window_visible: bool,

    pub backend: Backend,
    rx: mpsc::UnboundedReceiver<AppEvent>,
}

impl LatentState {
    pub fn new() -> Self {
        let config = load_config();
        let runtime = RuntimeInfo::detect();
        let sessions = load_sessions();
        let audio_caps = probe_audio_sources();
        let selected_monitor = audio_caps
            .sources
            .iter()
            .find(|s| s.kind == "monitor")
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let selected_mic = audio_caps
            .sources
            .iter()
            .find(|s| s.kind == "mic")
            .map(|s| s.id.clone())
            .unwrap_or_default();

        let active_p = config.active_config();
        let context_text = sessions
            .first()
            .map(|s| s.context.clone())
            .unwrap_or_default();

        let (backend, rx) = Backend::new();

        Self {
            setup_provider: config.active_provider.clone(),
            setup_api_key: TextEdit::new(&active_p.api_key).secure(),
            setup_show_key: false,
            setup_custom_model: TextEdit::new(&active_p.selected_model),
            setup_system_prompt: TextEdit::new(&config.system_prompt),
            setup_stt_mode: config.stt_mode.clone(),
            setup_whisper_model: TextEdit::new(&config.whisper_model_path),
            setup_whisper_bin: TextEdit::new(&config.whisper_bin_path),
            setup_chunk_seconds: config.chunk_seconds,
            settings_error: None,
            settings_open: false,
            config,
            runtime,
            sessions,
            active_session_idx: 0,
            sidebar_open: true,
            drawer_open: true,
            drawer_tab: DrawerTab::Transcript,
            open_menu: None,
            composer: TextEdit::new(""),
            context_edit: TextEdit::new(&context_text),
            manual_line: TextEdit::new(""),
            manual_speaker: "Others".to_string(),
            active_stream_id: None,
            active_stream_session_id: None,
            attached_image: None,
            capturing_screen: false,
            audio_caps,
            selected_monitor,
            selected_mic,
            active_channels: Vec::new(),
            audio_status: String::new(),
            audio_error: String::new(),
            export_feedback: false,
            window_visible: true,
            backend,
            rx,
        }
    }

    pub fn active_session(&self) -> &MeetingSession {
        let idx = self.active_session_idx.min(self.sessions.len().saturating_sub(1));
        &self.sessions[idx]
    }

    pub fn active_session_mut(&mut self) -> &mut MeetingSession {
        let idx = self.active_session_idx.min(self.sessions.len().saturating_sub(1));
        &mut self.sessions[idx]
    }

    pub fn is_streaming(&self) -> bool {
        self.active_stream_id.is_some()
    }

    pub fn save_sessions_quiet(&self) {
        let _ = save_sessions(&self.sessions);
    }

    pub fn save_config_quiet(&mut self) {
        if let Ok(storage) = save_config(&self.config) {
            self.runtime.secret_storage = storage.to_string();
        }
    }

    pub fn select_session(&mut self, idx: usize) {
        if idx < self.sessions.len() {
            // Flush current context edit back to active session before switching.
            let ctx = self.context_edit.text.clone();
            self.active_session_mut().context = ctx;
            self.active_session_idx = idx;
            let next_ctx = self.sessions[idx].context.clone();
            self.context_edit = TextEdit::new(&next_ctx);
            self.open_menu = None;
        }
    }

    pub fn new_meeting(&mut self) {
        let ctx = self.context_edit.text.clone();
        self.active_session_mut().context = ctx;
        self.sessions.insert(0, MeetingSession::new("New Meeting"));
        self.active_session_idx = 0;
        self.context_edit = TextEdit::new("");
        self.open_menu = None;
        self.save_sessions_quiet();
    }

    pub fn delete_session(&mut self, idx: usize) {
        if idx >= self.sessions.len() {
            return;
        }
        self.sessions.remove(idx);
        if self.sessions.is_empty() {
            self.sessions.push(MeetingSession::new("New Meeting"));
            self.active_session_idx = 0;
            self.context_edit = TextEdit::new("");
        } else if self.active_session_idx >= self.sessions.len() {
            self.active_session_idx = self.sessions.len() - 1;
            let ctx = self.sessions[self.active_session_idx].context.clone();
            self.context_edit = TextEdit::new(&ctx);
        }
        self.save_sessions_quiet();
    }

    pub fn sync_context_from_editor(&mut self) {
        let ctx = self.context_edit.text.clone();
        self.active_session_mut().context = ctx;
        self.save_sessions_quiet();
    }

    pub fn add_manual_transcript(&mut self) {
        let text = self.manual_line.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let time = now_ms();
        let speaker = self.manual_speaker.clone();
        self.active_session_mut().transcript.push(TranscriptEntry {
            id: format!("m-{}-{}", time, speaker.len()),
            speaker,
            text,
            time,
        });
        self.manual_line = TextEdit::new("");
        self.save_sessions_quiet();
    }

    pub fn clear_transcript(&mut self) {
        self.active_session_mut().transcript.clear();
        self.save_sessions_quiet();
    }

    pub fn refresh_audio_sources(&mut self) {
        self.audio_caps = probe_audio_sources();
        self.runtime.whisper_bin = self.audio_caps.whisper_bin.clone();
        self.audio_error.clear();
        if !self.audio_caps.sources.iter().any(|s| s.id == self.selected_monitor && s.kind == "monitor") {
            self.selected_monitor = self
                .audio_caps
                .sources
                .iter()
                .find(|s| s.kind == "monitor")
                .map(|s| s.id.clone())
                .unwrap_or_default();
        }
        if !self.audio_caps.sources.iter().any(|s| s.id == self.selected_mic && s.kind == "mic") {
            self.selected_mic = self
                .audio_caps
                .sources
                .iter()
                .find(|s| s.kind == "mic")
                .map(|s| s.id.clone())
                .unwrap_or_default();
        }
    }

    fn build_stt_config(&self) -> Result<SttConfig, String> {
        let p = self.config.active_config();
        if self.config.stt_mode != "local" && p.api_key.trim().is_empty() {
            return Err(
                "Set an API key in Settings (or switch STT to Local whisper-cli) first.".to_string(),
            );
        }
        Ok(SttConfig {
            mode: self.config.stt_mode.clone(),
            provider: self.config.active_provider.clone(),
            api_key: p.api_key,
            model_name: p.selected_model,
            whisper_bin: self.config.whisper_bin_path.clone(),
            whisper_model_path: self.config.whisper_model_path.clone(),
        })
    }

    pub fn toggle_audio_channel(&mut self, channel: &str) {
        self.audio_error.clear();
        if self.active_channels.iter().any(|c| c == channel) {
            self.backend.stop_audio_channel(channel.to_string());
            return;
        }
        let source = if channel == "monitor" {
            self.selected_monitor.clone()
        } else {
            self.selected_mic.clone()
        };
        if source.is_empty() {
            self.audio_error = format!(
                "No {} source selected.",
                if channel == "monitor" { "system monitor" } else { "microphone" }
            );
            return;
        }
        match self.build_stt_config() {
            Ok(stt) => {
                let speaker = if channel == "monitor" { "Others" } else { "You" }.to_string();
                self.backend.start_audio_channel(
                    channel.to_string(),
                    source,
                    speaker,
                    stt,
                    self.config.chunk_seconds,
                );
            }
            Err(e) => self.audio_error = e,
        }
    }

    pub fn listen_both(&mut self) {
        self.audio_error.clear();
        if !self.active_channels.is_empty() {
            self.backend.stop_all_audio();
            return;
        }
        let stt = match self.build_stt_config() {
            Ok(s) => s,
            Err(e) => {
                self.audio_error = e;
                return;
            }
        };
        if !self.selected_monitor.is_empty() {
            self.backend.start_audio_channel(
                "monitor".to_string(),
                self.selected_monitor.clone(),
                "Others".to_string(),
                stt.clone(),
                self.config.chunk_seconds,
            );
        }
        if !self.selected_mic.is_empty() {
            self.backend.start_audio_channel(
                "mic".to_string(),
                self.selected_mic.clone(),
                "You".to_string(),
                stt,
                self.config.chunk_seconds,
            );
        }
    }

    pub fn request_screen_capture(&mut self) {
        if self.capturing_screen || self.is_streaming() {
            return;
        }
        self.capturing_screen = true;
        self.backend.capture_screen(self.runtime.session_type.clone());
    }

    pub fn send_prompt(&mut self, override_text: Option<&str>, tx: &mut Tx) {
        if self.is_streaming() {
            return;
        }
        let raw = override_text
            .map(str::trim)
            .map(str::to_string)
            .unwrap_or_else(|| self.composer.text.trim().to_string());
        let img = self.attached_image.take();
        let text = if raw.is_empty() && img.is_some() {
            "Explain what is shown on this screen concisely for the meeting.".to_string()
        } else {
            raw
        };
        if text.is_empty() {
            self.attached_image = img;
            return;
        }

        let p_cfg = self.config.active_config();
        if p_cfg.api_key.trim().is_empty() {
            self.active_session_mut().messages.push(MessageEntry {
                role: "error".to_string(),
                text: "AI not configured. Open Settings and add your API key.".to_string(),
                time: now_ms(),
                has_image: false,
                stream_id: None,
                streaming: false,
            });
            self.settings_open = true;
            return;
        }

        if override_text.is_none() {
            self.composer = TextEdit::new("");
        }

        // Sync context editor before sending.
        let ctx_val = self.context_edit.text.clone();
        self.active_session_mut().context = ctx_val.clone();

        let prior_history: Vec<ChatMessage> = self
            .active_session()
            .messages
            .iter()
            .filter(|m| (m.role == "user" || m.role == "model") && !m.text.trim().is_empty())
            .map(|m| ChatMessage {
                role: m.role.clone(),
                text: m.text.clone(),
            })
            .collect();

        let transcript = if self.config.include_transcript {
            let t = self.active_session().transcript_text();
            if t.is_empty() { None } else { Some(t) }
        } else {
            None
        };

        let sys_prompt = build_system_prompt(
            if self.config.system_prompt.trim().is_empty() {
                None
            } else {
                Some(self.config.system_prompt.as_str())
            },
            if ctx_val.trim().is_empty() {
                None
            } else {
                Some(ctx_val.as_str())
            },
            transcript.as_deref(),
        );

        let request_id = format!("req-{}", now_ms());
        let session_id = self.active_session().id.clone();
        let has_image = img.is_some();

        let sess = self.active_session_mut();
        if sess.messages.is_empty() && (sess.title == "New Meeting" || sess.title == "Welcome Meeting") {
            let mut title: String = text.chars().take(38).collect();
            if text.chars().count() > 38 {
                title.push('…');
            }
            sess.title = title;
        }
        sess.messages.push(MessageEntry {
            role: "user".to_string(),
            text: text.clone(),
            time: now_ms(),
            has_image,
            stream_id: None,
            streaming: false,
        });
        sess.messages.push(MessageEntry {
            role: "model".to_string(),
            text: String::new(),
            time: now_ms(),
            has_image: false,
            stream_id: Some(request_id.clone()),
            streaming: true,
        });

        self.active_stream_id = Some(request_id.clone());
        self.active_stream_session_id = Some(session_id);
        self.save_sessions_quiet();
        tx.scroll_to_bottom("chat-scroll");

        self.backend.spawn_stream(
            request_id,
            self.config.active_provider.clone(),
            p_cfg.api_key,
            p_cfg.selected_model,
            sys_prompt,
            prior_history,
            text,
            img.as_ref().map(|i| i.data_base64.clone()),
            img.as_ref().map(|i| i.mime_type.clone()),
        );
    }

    pub fn stop_stream(&mut self) {
        if let Some(id) = self.active_stream_id.clone() {
            self.backend.cancel_stream(&id);
        }
    }

    pub fn open_settings(&mut self) {
        let prov = self.config.active_provider.clone();
        let p_cfg = self.config.active_config();
        self.setup_provider = prov;
        self.setup_show_key = false;
        self.setup_api_key = TextEdit::new(&p_cfg.api_key).secure();
        self.setup_custom_model = TextEdit::new(&p_cfg.selected_model);
        self.setup_system_prompt = TextEdit::new(&self.config.system_prompt);
        self.setup_stt_mode = self.config.stt_mode.clone();
        self.setup_whisper_model = TextEdit::new(&self.config.whisper_model_path);
        self.setup_whisper_bin = TextEdit::new(&self.config.whisper_bin_path);
        self.setup_chunk_seconds = self.config.chunk_seconds;
        self.settings_error = None;
        self.open_menu = None;
        self.settings_open = true;
    }

    pub fn switch_setup_provider(&mut self, provider: &str) {
        self.setup_provider = provider.to_string();
        let p_cfg = self.config.providers.get(provider).cloned().unwrap_or_else(|| {
            let def = models_for(provider)[0].0;
            crate::storage::ProviderConfig {
                api_key: String::new(),
                selected_model: def.to_string(),
            }
        });
        let mut edit = TextEdit::new(&p_cfg.api_key);
        edit.set_secure(!self.setup_show_key);
        self.setup_api_key = edit;
        self.setup_custom_model = TextEdit::new(&p_cfg.selected_model);
        self.open_menu = None;
    }

    pub fn save_settings(&mut self, tx: &mut Tx) {
        let fallback_model = models_for(&self.setup_provider)[0].0.to_string();
        let model = {
            let m = self.setup_custom_model.text.trim();
            if m.is_empty() { fallback_model } else { m.to_string() }
        };
        let entry = self
            .config
            .providers
            .entry(self.setup_provider.clone())
            .or_insert_with(|| crate::storage::ProviderConfig {
                api_key: String::new(),
                selected_model: model.clone(),
            });
        entry.api_key = self.setup_api_key.text.trim().to_string();
        entry.selected_model = model;
        self.config.active_provider = self.setup_provider.clone();
        self.config.system_prompt = self.setup_system_prompt.text.clone();
        self.config.stt_mode = self.setup_stt_mode.clone();
        self.config.whisper_model_path = self.setup_whisper_model.text.trim().to_string();
        self.config.whisper_bin_path = self.setup_whisper_bin.text.trim().to_string();
        self.config.chunk_seconds = self.setup_chunk_seconds.clamp(3, 15);
        tx.set_window_opacity(self.config.opacity as f32);

        match save_config(&self.config) {
            Ok(storage) => {
                self.runtime.secret_storage = storage.to_string();
                self.settings_error = None;
                self.settings_open = false;
                self.open_menu = None;
            }
            Err(e) => {
                self.settings_error = Some(e);
            }
        }
    }

    pub fn drain_events(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.rx.try_recv() {
            changed = true;
            match ev {
                AppEvent::StreamChunk { request_id, delta } => {
                    if let Some(sess_id) = self.active_stream_session_id.clone() {
                        if let Some(sess) = self.sessions.iter_mut().find(|s| s.id == sess_id) {
                            if let Some(last) = sess.messages.last_mut() {
                                if last.stream_id.as_deref() == Some(request_id.as_str()) {
                                    last.text.push_str(&delta);
                                }
                            }
                        }
                    }
                    tx.scroll_to_bottom("chat-scroll");
                }
                AppEvent::StreamDone { request_id } => {
                    if let Some(sess_id) = self.active_stream_session_id.clone() {
                        if let Some(sess) = self.sessions.iter_mut().find(|s| s.id == sess_id) {
                            for m in &mut sess.messages {
                                if m.stream_id.as_deref() == Some(request_id.as_str()) {
                                    m.streaming = false;
                                }
                            }
                        }
                    }
                    if self.active_stream_id.as_deref() == Some(request_id.as_str()) {
                        self.active_stream_id = None;
                        self.active_stream_session_id = None;
                    }
                    self.save_sessions_quiet();
                }
                AppEvent::StreamError { request_id, error } => {
                    if let Some(sess_id) = self.active_stream_session_id.clone() {
                        if let Some(sess) = self.sessions.iter_mut().find(|s| s.id == sess_id) {
                            sess.messages.retain(|m| {
                                !(m.stream_id.as_deref() == Some(request_id.as_str()) && m.text.is_empty())
                            });
                            sess.messages.push(MessageEntry {
                                role: "error".to_string(),
                                text: error,
                                time: now_ms(),
                                has_image: false,
                                stream_id: None,
                                streaming: false,
                            });
                        }
                    }
                    if self.active_stream_id.as_deref() == Some(request_id.as_str()) {
                        self.active_stream_id = None;
                        self.active_stream_session_id = None;
                    }
                    self.save_sessions_quiet();
                }
                AppEvent::Audio(AudioEvent::Chunk(entry)) => {
                    self.active_session_mut().transcript.push(entry);
                    self.save_sessions_quiet();
                    tx.scroll_to_bottom("transcript-scroll");
                }
                AppEvent::Audio(AudioEvent::Status { active_channels, message }) => {
                    self.active_channels = active_channels;
                    self.audio_status = message;
                }
                AppEvent::Audio(AudioEvent::Error { channel, error }) => {
                    self.audio_error = format!("[{}] {}", channel, error);
                }
                AppEvent::ScreenCaptured(res) => {
                    self.capturing_screen = false;
                    self.attached_image = Some(res);
                }
                AppEvent::ScreenError(err) => {
                    self.capturing_screen = false;
                    self.active_session_mut().messages.push(MessageEntry {
                        role: "error".to_string(),
                        text: err,
                        time: now_ms(),
                        has_image: false,
                        stream_id: None,
                        streaming: false,
                    });
                }
            }
        }
        changed
    }

    // Named scenes for headless verification (`--scene active`, `--scene settings`).
    pub fn apply_scene_active(&mut self) {
        self.settings_open = false;
        let mut demo = MeetingSession::new("Q1 Architecture Sync");
        demo.context = "Goal: align on Linux PipeWire capture latency and rollout schedule.\nAttendees: Maya (PM), Raj (Backend), You.".to_string();
        demo.transcript = vec![
            TranscriptEntry {
                id: "t1".into(),
                speaker: "Others".into(),
                text: "Can we keep end-to-end transcription latency under 6 seconds on Wayland?".into(),
                time: now_ms(),
            },
            TranscriptEntry {
                id: "t2".into(),
                speaker: "You".into(),
                text: "Yes, chunking parec at 4-second intervals with RMS silence gating handles that cleanly.".into(),
                time: now_ms(),
            },
            TranscriptEntry {
                id: "t3".into(),
                speaker: "Others".into(),
                text: "What about storing the provider API key securely on GNOME and KDE?".into(),
                time: now_ms(),
            },
        ];
        demo.messages = vec![
            MessageEntry {
                role: "user".into(),
                text: "Suggest a concise reply to the API key security question.".into(),
                time: now_ms(),
                has_image: false,
                stream_id: None,
                streaming: false,
            },
            MessageEntry {
                role: "model".into(),
                text: "Here are two quick options:\n\n- **Short:** \"We store API keys directly in the Linux **Secret Service keychain** (GNOME Keyring / KWallet) via `keyring`, with an automatic `0600` config fallback on minimal window managers.\"\n- **Follow-up:** \"Nothing is written to logs or sent in URL query strings — Gemini keys go in `x-goog-api-key` headers.\"".into(),
                time: now_ms(),
                has_image: false,
                stream_id: None,
                streaming: false,
            },
        ];
        self.context_edit = TextEdit::new(&demo.context);
        self.sessions = vec![demo, MeetingSession::new("Design Review")];
        self.active_session_idx = 0;
        self.audio_caps = AudioCapabilities {
            sources: vec![
                crate::audio_linux::AudioSourceInfo {
                    id: "alsa_output.pci.analog-stereo.monitor".into(),
                    label: "pci analog-stereo".into(),
                    kind: "monitor".into(),
                },
                crate::audio_linux::AudioSourceInfo {
                    id: "alsa_input.usb-mic.mono-fallback".into(),
                    label: "usb-mic mono-fallback".into(),
                    kind: "mic".into(),
                },
            ],
            whisper_bin: Some("whisper-cli".into()),
            note: None,
        };
        self.selected_monitor = "alsa_output.pci.analog-stereo.monitor".into();
        self.selected_mic = "alsa_input.usb-mic.mono-fallback".into();
        self.active_channels = vec!["mic".into(), "monitor".into()];
        self.audio_status = "Listening (mic + monitor)".into();
    }

    pub fn apply_scene_settings(&mut self) {
        self.apply_scene_active();
        self.open_settings();
    }
}
