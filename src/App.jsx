import React, { useState, useEffect, useRef, useCallback } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import ReactMarkdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import {
  PROVIDERS,
  MEETING_QUICK_ACTIONS,
  DEFAULT_SYSTEM_PROMPT_PLACEHOLDER,
  createSession,
} from './constants';

function CodeBlock({ className, children }) {
  const [copied, setCopied] = useState(false);
  const code = String(children).replace(/\n$/, '');
  const handleCopy = () => {
    navigator.clipboard.writeText(code).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  };
  return (
    <pre className={className}>
      <button className="copy-code-btn" onClick={handleCopy}>
        {copied ? 'Copied!' : 'Copy'}
      </button>
      <code>{code}</code>
    </pre>
  );
}

function formatTranscriptForPrompt(transcript = []) {
  return transcript
    .map((entry) => `${entry.speaker}: ${entry.text}`)
    .join('\n');
}

function buildMarkdownExport(session) {
  const lines = [`# ${session.title}`];
  if (session.createdAt) {
    lines.push(`_Created: ${new Date(session.createdAt).toLocaleString()}_`);
  }
  if (session.context?.trim()) {
    lines.push('', '## Meeting Context & Notes', session.context.trim());
  }
  if (session.transcript?.length) {
    lines.push('', '## Transcript');
    for (const t of session.transcript) {
      const ts = t.time ? new Date(t.time).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' }) : '';
      lines.push(`- **${t.speaker}**${ts ? ` (${ts})` : ''}: ${t.text}`);
    }
  }
  if (session.messages?.length) {
    lines.push('', '## Assistant Q&A');
    for (const m of session.messages) {
      if (m.role === 'error') continue;
      const who = m.role === 'user' ? 'You' : 'Latent';
      lines.push('', `### ${who}`, m.hasImage ? `${m.text}\n_[Screenshot attached]_` : m.text);
    }
  }
  return lines.join('\n');
}

function normalizeSession(raw) {
  if (!raw || typeof raw !== 'object') return createSession();
  return {
    id: String(raw.id || `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`),
    title: typeof raw.title === 'string' && raw.title.trim() ? raw.title : 'New Meeting',
    createdAt: typeof raw.createdAt === 'number' ? raw.createdAt : Date.now(),
    context: typeof raw.context === 'string' ? raw.context : '',
    transcript: Array.isArray(raw.transcript) ? raw.transcript : [],
    messages: Array.isArray(raw.messages) ? raw.messages : [],
  };
}

function App() {
  const [error, setError] = useState(null);
  const [config, setConfig] = useState(null);
  const [runtimeInfo, setRuntimeInfo] = useState(null);

  const [sessions, setSessions] = useState(() => [createSession('Welcome Meeting')]);
  const [activeSessionId, setActiveSessionId] = useState(null);

  const [input, setInput] = useState('');
  const [isStreaming, setIsStreaming] = useState(false);

  // Attached screen/slide capture state
  const [attachedImage, setAttachedImage] = useState(null); // { mimeType, dataBase64, bytes, tool }
  const [isCapturingScreen, setIsCapturingScreen] = useState(false);

  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [drawerOpen, setDrawerOpen] = useState(true);
  const [drawerTab, setDrawerTab] = useState('transcript'); // 'transcript' | 'context'
  const [showSettings, setShowSettings] = useState(false);

  // Settings form state
  const [setupProvider, setSetupProvider] = useState('google');
  const [setupApiKey, setSetupApiKey] = useState('');
  const [setupCustomModel, setSetupCustomModel] = useState('');
  const [setupSystemPrompt, setSetupSystemPrompt] = useState('');
  const [setupSttMode, setSetupSttMode] = useState('cloud');
  const [setupWhisperModel, setSetupWhisperModel] = useState('');
  const [setupWhisperBin, setSetupWhisperBin] = useState('');
  const [setupChunkSeconds, setSetupChunkSeconds] = useState(6);
  const [showApiKey, setShowApiKey] = useState(false);

  // Dual-stream Linux audio state
  const [audioCaps, setAudioCaps] = useState(null);
  const [selectedMonitorSource, setSelectedMonitorSource] = useState('');
  const [selectedMicSource, setSelectedMicSource] = useState('');
  const [activeChannels, setActiveChannels] = useState([]); // ["mic", "monitor"]
  const [audioStatus, setAudioStatus] = useState('');
  const [audioError, setAudioError] = useState('');
  const [manualSpeaker, setManualSpeaker] = useState('Others');
  const [manualLine, setManualLine] = useState('');

  const [exportCopied, setExportCopied] = useState(false);

  const chatEndRef = useRef(null);
  const transcriptEndRef = useRef(null);
  const inputRef = useRef(null);
  const sessionsLoadedRef = useRef(false);
  const saveTimerRef = useRef(null);
  const activeStreamRef = useRef(null); // { requestId, sessionId }
  const activeSessionIdRef = useRef(null);

  const activeSession =
    sessions.find((s) => s.id === activeSessionId) || sessions[0] || null;
  const messages = activeSession ? activeSession.messages : [];
  const transcript = activeSession ? activeSession.transcript : [];
  const isMonitorListening = activeChannels.includes('monitor');
  const isMicListening = activeChannels.includes('mic');
  const isListening = activeChannels.length > 0;

  useEffect(() => {
    activeSessionIdRef.current = activeSession?.id || null;
  }, [activeSession?.id]);

  // Auto-resize textarea based on content.
  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${Math.min(el.scrollHeight, 120)}px`;
  }, [input]);

  const refreshAudioSources = useCallback(async () => {
    try {
      const caps = await invoke('get_audio_sources');
      setAudioCaps(caps);
      setAudioError('');
      const monitors = caps.sources.filter((s) => s.kind === 'monitor');
      const mics = caps.sources.filter((s) => s.kind === 'mic');
      setSelectedMonitorSource((prev) =>
        prev && monitors.some((s) => s.id === prev) ? prev : monitors[0]?.id || ''
      );
      setSelectedMicSource((prev) =>
        prev && mics.some((s) => s.id === prev) ? prev : mics[0]?.id || ''
      );
    } catch (e) {
      setAudioError(typeof e === 'string' ? e : e.message || String(e));
    }
  }, []);

  const refreshRuntimeInfo = useCallback(async () => {
    const info = await invoke('get_runtime_info').catch(() => null);
    if (info) setRuntimeInfo(info);
  }, []);

  // Init config, saved sessions, runtime info, and Linux audio sources.
  useEffect(() => {
    async function init() {
      try {
        const [currentConfig, savedSessions, info] = await Promise.all([
          invoke('get_config'),
          invoke('load_sessions').catch(() => []),
          invoke('get_runtime_info').catch(() => null),
        ]);

        setConfig(currentConfig);
        setRuntimeInfo(info);

        const activeProv = currentConfig.activeProvider || 'google';
        const pConfig = currentConfig.providers?.[activeProv] || { apiKey: '', selectedModel: '' };
        setSetupProvider(activeProv);
        setSetupApiKey(pConfig.apiKey || '');
        setSetupCustomModel(pConfig.selectedModel || '');
        setSetupSystemPrompt(currentConfig.systemPrompt || '');
        setSetupSttMode(currentConfig.sttMode || 'cloud');
        setSetupWhisperModel(currentConfig.whisperModelPath || '');
        setSetupWhisperBin(currentConfig.whisperBinPath || '');
        setSetupChunkSeconds(currentConfig.chunkSeconds || 6);

        if (!pConfig.apiKey) {
          setShowSettings(true);
        }

        if (Array.isArray(savedSessions) && savedSessions.length > 0) {
          const normalized = savedSessions.map(normalizeSession);
          setSessions(normalized);
          setActiveSessionId(normalized[0].id);
        } else {
          const initial = createSession('New Meeting');
          setSessions([initial]);
          setActiveSessionId(initial.id);
        }
        sessionsLoadedRef.current = true;
      } catch (e) {
        setError(typeof e === 'string' ? e : e.message || String(e));
      }
    }

    init();
    refreshAudioSources();
  }, [refreshAudioSources]);

  // Persist sessions (debounced).
  useEffect(() => {
    if (!sessionsLoadedRef.current) return;
    if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    saveTimerRef.current = setTimeout(() => {
      invoke('save_sessions', { sessions }).catch(() => {});
    }, 400);
    return () => {
      if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    };
  }, [sessions]);

  // Subscribe to Tauri streaming & live transcript events.
  useEffect(() => {
    let unlisteners = [];
    let cancelled = false;

    async function subscribe() {
      const u1 = await listen('ai-stream-chunk', (event) => {
        const { requestId, delta } = event.payload || {};
        const current = activeStreamRef.current;
        if (!current || current.requestId !== requestId || !delta) return;

        setSessions((prev) =>
          prev.map((s) => {
            if (s.id !== current.sessionId) return s;
            const msgs = [...s.messages];
            const last = msgs[msgs.length - 1];
            if (last && last.role === 'model' && last.streamId === requestId) {
              msgs[msgs.length - 1] = { ...last, text: last.text + delta };
            } else {
              msgs.push({ role: 'model', text: delta, time: Date.now(), streamId: requestId });
            }
            return { ...s, messages: msgs };
          })
        );
      });

      const u2 = await listen('ai-stream-done', (event) => {
        const { requestId } = event.payload || {};
        const current = activeStreamRef.current;
        if (!current || current.requestId !== requestId) return;

        setSessions((prev) =>
          prev.map((s) => {
            if (s.id !== current.sessionId) return s;
            const msgs = s.messages.map((m) =>
              m.streamId === requestId ? { ...m, streaming: false } : m
            );
            return { ...s, messages: msgs };
          })
        );
        activeStreamRef.current = null;
        setIsStreaming(false);
        inputRef.current?.focus();
      });

      const u3 = await listen('ai-stream-error', (event) => {
        const { requestId, error: errText } = event.payload || {};
        const current = activeStreamRef.current;
        if (!current || current.requestId !== requestId) return;

        setSessions((prev) =>
          prev.map((s) => {
            if (s.id !== current.sessionId) return s;
            const msgs = s.messages.filter(
              (m) => !(m.streamId === requestId && !m.text)
            );
            msgs.push({
              role: 'error',
              text: errText || 'Unknown AI error',
              time: Date.now(),
            });
            return { ...s, messages: msgs };
          })
        );
        activeStreamRef.current = null;
        setIsStreaming(false);
        inputRef.current?.focus();
      });

      const u4 = await listen('transcript-chunk', (event) => {
        const entry = event.payload;
        const targetId = activeSessionIdRef.current;
        if (!entry?.text || !targetId) return;
        setSessions((prev) =>
          prev.map((s) =>
            s.id === targetId
              ? { ...s, transcript: [...s.transcript, entry] }
              : s
          )
        );
      });

      const u5 = await listen('transcript-status', (event) => {
        const st = event.payload || {};
        setActiveChannels(Array.isArray(st.activeChannels) ? st.activeChannels : []);
        setAudioStatus(st.message || '');
      });

      const u6 = await listen('transcript-error', (event) => {
        const ch = event.payload?.channel;
        const err = event.payload?.error || 'Audio capture error';
        setAudioError(ch ? `[${ch}] ${err}` : err);
      });

      if (cancelled) {
        [u1, u2, u3, u4, u5, u6].forEach((fn) => fn());
      } else {
        unlisteners = [u1, u2, u3, u4, u5, u6];
      }
    }

    subscribe();
    return () => {
      cancelled = true;
      unlisteners.forEach((fn) => fn());
    };
  }, []);

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [messages.length, isStreaming]);

  useEffect(() => {
    transcriptEndRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [transcript.length]);

  useEffect(() => {
    const handleKey = (e) => {
      if (e.key === 'Escape') {
        if (showSettings) setShowSettings(false);
        else if (isStreaming) handleStopStream();
      }
    };
    window.addEventListener('keydown', handleKey);
    return () => window.removeEventListener('keydown', handleKey);
  }, [showSettings, isStreaming]);

  async function persistConfig(nextConfig) {
    setConfig(nextConfig);
    try {
      await invoke('save_config', { config: nextConfig });
      await refreshRuntimeInfo();
    } catch (e) {
      setError(typeof e === 'string' ? e : e.message || String(e));
    }
  }

  async function handleCaptureScreen() {
    if (isCapturingScreen) return;
    setIsCapturingScreen(true);
    try {
      const result = await invoke('capture_screen');
      setAttachedImage(result);
      inputRef.current?.focus();
    } catch (e) {
      const msg = typeof e === 'string' ? e : e.message || String(e);
      if (activeSession) {
        const id = activeSession.id;
        setSessions((prev) =>
          prev.map((s) =>
            s.id === id
              ? { ...s, messages: [...s.messages, { role: 'error', text: msg, time: Date.now() }] }
              : s
          )
        );
      }
    } finally {
      setIsCapturingScreen(false);
    }
  }

  async function handleSend(overrideText) {
    const rawText = typeof overrideText === 'string' ? overrideText.trim() : input.trim();
    const imgToSend = attachedImage;
    const text = rawText || (imgToSend ? 'Explain what is shown on this screen concisely for the meeting.' : '');
    if (!text || isStreaming || !activeSession) return;

    const sessionId = activeSession.id;
    const priorHistory = activeSession.messages
      .filter((m) => (m.role === 'user' || m.role === 'model') && m.text.trim())
      .map((m) => ({ role: m.role, text: m.text }));

    const requestId = `req-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
    const userEntry = {
      role: 'user',
      text,
      time: Date.now(),
      hasImage: Boolean(imgToSend),
    };
    const placeholder = {
      role: 'model',
      text: '',
      time: Date.now(),
      streamId: requestId,
      streaming: true,
    };

    if (typeof overrideText !== 'string') {
      setInput('');
    }
    if (imgToSend) {
      setAttachedImage(null);
    }

    const shouldTitle =
      activeSession.messages.length === 0 &&
      (activeSession.title === 'New Meeting' || activeSession.title === 'Welcome Meeting');
    const autoTitle = shouldTitle
      ? text.slice(0, 38) + (text.length > 38 ? '…' : '')
      : activeSession.title;

    setSessions((prev) =>
      prev.map((s) =>
        s.id === sessionId
          ? { ...s, title: autoTitle, messages: [...s.messages, userEntry, placeholder] }
          : s
      )
    );

    activeStreamRef.current = { requestId, sessionId };
    setIsStreaming(true);

    try {
      await invoke('stream_ai', {
        requestId,
        userMessage: text,
        chatHistory: priorHistory,
        meetingContext: activeSession.context || null,
        transcript: formatTranscriptForPrompt(activeSession.transcript) || null,
        systemPrompt: config?.systemPrompt || null,
        imageBase64: imgToSend?.dataBase64 || null,
        imageMime: imgToSend?.mimeType || null,
      });
    } catch (e) {
      const errMsg = typeof e === 'string' ? e : e.message || String(e);
      setSessions((prev) =>
        prev.map((s) => {
          if (s.id !== sessionId) return s;
          const msgs = s.messages.filter((m) => m.streamId !== requestId);
          msgs.push({ role: 'error', text: errMsg, time: Date.now() });
          return { ...s, messages: msgs };
        })
      );
      activeStreamRef.current = null;
      setIsStreaming(false);
    }
  }

  async function handleStopStream() {
    const current = activeStreamRef.current;
    if (!current) return;
    try {
      await invoke('cancel_ai_stream', { requestId: current.requestId });
    } catch {
      // ignore cancel errors
    }
  }

  function handleNewMeeting() {
    const next = createSession('New Meeting');
    setSessions((prev) => [next, ...prev]);
    setActiveSessionId(next.id);
    inputRef.current?.focus();
  }

  function handleDeleteSession(id, e) {
    e.stopPropagation();
    setSessions((prev) => {
      const remaining = prev.filter((s) => s.id !== id);
      if (remaining.length === 0) {
        const fresh = createSession('New Meeting');
        setActiveSessionId(fresh.id);
        return [fresh];
      }
      if (id === activeSessionId) {
        setActiveSessionId(remaining[0].id);
      }
      return remaining;
    });
  }

  function handleUpdateContext(value) {
    if (!activeSession) return;
    const id = activeSession.id;
    setSessions((prev) => prev.map((s) => (s.id === id ? { ...s, context: value } : s)));
  }

  function handleAddManualTranscript(e) {
    e?.preventDefault();
    const text = manualLine.trim();
    if (!text || !activeSession) return;
    const entry = {
      id: `m-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      speaker: manualSpeaker,
      text,
      time: Date.now(),
    };
    const id = activeSession.id;
    setSessions((prev) =>
      prev.map((s) => (s.id === id ? { ...s, transcript: [...s.transcript, entry] } : s))
    );
    setManualLine('');
  }

  function handleClearTranscript() {
    if (!activeSession) return;
    const id = activeSession.id;
    setSessions((prev) => prev.map((s) => (s.id === id ? { ...s, transcript: [] } : s)));
  }

  async function handleToggleChannel(channel) {
    setAudioError('');
    const isActive = activeChannels.includes(channel);
    if (isActive) {
      await invoke('stop_audio_channel', { channel }).catch(() => {});
      return;
    }

    const source = channel === 'monitor' ? selectedMonitorSource : selectedMicSource;
    const speaker = channel === 'monitor' ? 'Others' : 'You';
    if (!source) {
      setAudioError(`No ${channel === 'monitor' ? 'system audio monitor' : 'microphone'} source selected.`);
      return;
    }

    try {
      await invoke('start_audio_capture', {
        channel,
        source,
        speaker,
        chunkSeconds: config?.chunkSeconds || 6,
      });
    } catch (e) {
      setAudioError(typeof e === 'string' ? e : e.message || String(e));
    }
  }

  async function handleListenBoth() {
    setAudioError('');
    if (isListening) {
      await invoke('stop_audio_capture').catch(() => {});
      return;
    }
    const jobs = [];
    if (selectedMonitorSource) {
      jobs.push(
        invoke('start_audio_capture', {
          channel: 'monitor',
          source: selectedMonitorSource,
          speaker: 'Others',
          chunkSeconds: config?.chunkSeconds || 6,
        })
      );
    }
    if (selectedMicSource) {
      jobs.push(
        invoke('start_audio_capture', {
          channel: 'mic',
          source: selectedMicSource,
          speaker: 'You',
          chunkSeconds: config?.chunkSeconds || 6,
        })
      );
    }
    try {
      await Promise.all(jobs);
    } catch (e) {
      setAudioError(typeof e === 'string' ? e : e.message || String(e));
    }
  }

  function handleExportMarkdown() {
    if (!activeSession) return;
    const md = buildMarkdownExport(activeSession);
    navigator.clipboard.writeText(md).then(() => {
      setExportCopied(true);
      setTimeout(() => setExportCopied(false), 2000);
    });
  }

  function handleCopyMessage(text) {
    navigator.clipboard.writeText(text);
  }

  async function handleTogglePin() {
    if (!config) return;
    const nextPin = !config.alwaysOnTop;
    const nextConfig = { ...config, alwaysOnTop: nextPin };
    setConfig(nextConfig);
    await invoke('set_always_on_top', { enabled: nextPin }).catch(() => {});
    await invoke('save_config', { config: nextConfig }).catch(() => {});
  }

  async function handleProviderChange(providerId) {
    if (!config) return;
    const nextConfig = { ...config, activeProvider: providerId };
    const pConfig = nextConfig.providers[providerId] || { apiKey: '', selectedModel: '' };
    setConfig(nextConfig);
    setSetupProvider(providerId);
    setSetupApiKey(pConfig.apiKey || '');
    setSetupCustomModel(pConfig.selectedModel || '');
    if (!pConfig.apiKey) {
      setShowSettings(true);
    } else {
      await invoke('save_config', { config: nextConfig }).catch(() => {});
      await refreshRuntimeInfo();
    }
  }

  async function handleModelChange(modelId) {
    if (!config) return;
    const nextConfig = {
      ...config,
      providers: {
        ...config.providers,
        [config.activeProvider]: {
          ...config.providers[config.activeProvider],
          selectedModel: modelId,
        },
      },
    };
    setSetupCustomModel(modelId);
    await persistConfig(nextConfig);
  }

  function openSettings() {
    if (config) {
      const prov = config.activeProvider;
      const pCfg = config.providers[prov] || { apiKey: '', selectedModel: '' };
      setSetupProvider(prov);
      setSetupApiKey(pCfg.apiKey || '');
      setSetupCustomModel(pCfg.selectedModel || '');
      setSetupSystemPrompt(config.systemPrompt || '');
      setSetupSttMode(config.sttMode || 'cloud');
      setSetupWhisperModel(config.whisperModelPath || '');
      setSetupWhisperBin(config.whisperBinPath || '');
      setSetupChunkSeconds(config.chunkSeconds || 6);
    }
    refreshRuntimeInfo();
    setShowSettings(true);
  }

  function handleSetupProviderChange(providerId) {
    setSetupProvider(providerId);
    const pCfg = config?.providers?.[providerId] || { apiKey: '', selectedModel: '' };
    setSetupApiKey(pCfg.apiKey || '');
    setSetupCustomModel(pCfg.selectedModel || '');
  }

  async function handleSaveSettings() {
    if (!config) return;
    const trimmedKey = setupApiKey.trim();
    const fallbackModel = PROVIDERS[setupProvider].models[0].id;
    const trimmedModel = setupCustomModel.trim() || fallbackModel;

    const nextConfig = {
      ...config,
      activeProvider: setupProvider,
      systemPrompt: setupSystemPrompt,
      sttMode: setupSttMode,
      whisperModelPath: setupWhisperModel.trim(),
      whisperBinPath: setupWhisperBin.trim(),
      chunkSeconds: Math.max(3, Math.min(15, Number(setupChunkSeconds) || 6)),
      providers: {
        ...config.providers,
        [setupProvider]: {
          ...config.providers[setupProvider],
          apiKey: trimmedKey,
          selectedModel: trimmedModel,
        },
      },
    };

    try {
      await invoke('save_config', { config: nextConfig });
      setConfig(nextConfig);
      await refreshRuntimeInfo();
      setShowSettings(false);
    } catch (e) {
      alert(`Error saving settings: ${e}`);
    }
  }

  function handleInputKeyDown(e) {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      handleSend();
    }
  }

  if (error) return <div className="fatal-error">Error: {error}</div>;
  if (!config || !activeSession) return <div className="empty-state"><p>Loading...</p></div>;

  const activePConfig = config.providers[config.activeProvider] || { apiKey: '', selectedModel: '' };
  const presetModels = PROVIDERS[config.activeProvider].models;
  const hasCustomSelected =
    activePConfig.selectedModel &&
    !presetModels.some((m) => m.id === activePConfig.selectedModel);
  const setupProviderMeta = PROVIDERS[setupProvider];
  const waylandShortcutWarning =
    runtimeInfo?.os === 'linux' &&
    runtimeInfo?.sessionType === 'wayland' &&
    !runtimeInfo?.shortcutRegistered;
  const monitorSources = audioCaps?.sources?.filter((s) => s.kind === 'monitor') || [];
  const micSources = audioCaps?.sources?.filter((s) => s.kind === 'mic') || [];

  return (
    <div className="app-container" style={{ opacity: config.opacity ?? 1 }}>
      <div className="bg-orbs">
        <div className="bg-orb" />
        <div className="bg-orb" />
        <div className="bg-orb" />
      </div>

      {/* ── Sidebar ── */}
      <div className={`sidebar${sidebarOpen ? '' : ' collapsed'}`}>
        <div className="sidebar-header">
          <div className="sidebar-logo">
            <img src="logo.svg" alt="Latent" className="sidebar-logo-img" />
            <h1>Latent</h1>
          </div>
          <button
            className="sidebar-toggle"
            onClick={() => setSidebarOpen((o) => !o)}
            title={sidebarOpen ? 'Collapse sidebar' : 'Expand sidebar'}
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <polyline points="15 18 9 12 15 6" />
            </svg>
          </button>
        </div>

        <button className="new-chat-btn" onClick={handleNewMeeting}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
            <line x1="12" y1="5" x2="12" y2="19" />
            <line x1="5" y1="12" x2="19" y2="12" />
          </svg>
          <span>New Meeting</span>
        </button>

        <div className="conversation-list">
          {sessions.map((sess) => (
            <div
              key={sess.id}
              className={`conversation-item ${sess.id === activeSession.id ? 'active' : ''}`}
              onClick={() => setActiveSessionId(sess.id)}
              title={sess.title}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
              </svg>
              <span className="conversation-title">{sess.title}</span>
              <button
                className="conversation-delete-btn"
                onClick={(e) => handleDeleteSession(sess.id, e)}
                title="Delete meeting"
              >
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <line x1="18" y1="6" x2="6" y2="18" />
                  <line x1="6" y1="6" x2="18" y2="18" />
                </svg>
              </button>
            </div>
          ))}
        </div>

        <div className="sidebar-footer">
          <button className="sidebar-footer-btn" onClick={handleExportMarkdown} title="Copy meeting as Markdown">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2" />
              <rect x="8" y="2" width="8" height="4" rx="1" ry="1" />
            </svg>
            <span>{exportCopied ? 'Copied Markdown!' : 'Export Notes'}</span>
          </button>
          <button className="sidebar-footer-btn" onClick={openSettings}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <circle cx="12" cy="12" r="3" />
              <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
            </svg>
            <span>Settings</span>
          </button>
        </div>
      </div>

      {/* ── Main Area ── */}
      <div className="main-area">
        <div className="main-header">
          <select
            className="header-select"
            value={config.activeProvider}
            onChange={(e) => handleProviderChange(e.target.value)}
          >
            <option value="google">Google Gemini</option>
            <option value="openai">OpenAI</option>
          </select>
          <select
            className="header-select"
            value={activePConfig.selectedModel}
            onChange={(e) => handleModelChange(e.target.value)}
          >
            {presetModels.map((m) => (
              <option key={m.id} value={m.id}>{m.name}</option>
            ))}
            {hasCustomSelected && (
              <option value={activePConfig.selectedModel}>
                {activePConfig.selectedModel} (Custom)
              </option>
            )}
          </select>

          <div className="header-actions">
            <button
              className={`header-icon-btn ${config.alwaysOnTop ? 'active' : ''}`}
              onClick={handleTogglePin}
              title={config.alwaysOnTop ? 'Unpin window' : 'Keep window always on top'}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <line x1="12" y1="17" x2="12" y2="22" />
                <path d="M5 17h14v-1.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V6h1a2 2 0 0 0 0-4H8a2 2 0 0 0 0 4h1v4.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24Z" />
              </svg>
              <span>{config.alwaysOnTop ? 'Pinned' : 'Pin'}</span>
            </button>

            <button
              className={`header-icon-btn ${drawerOpen ? 'active' : ''}`}
              onClick={() => setDrawerOpen((o) => !o)}
              title="Toggle transcript and meeting context panel"
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="M12 1a3 3 0 0 0-3 3v8a3 3 0 0 0 6 0V4a3 3 0 0 0-3-3z" />
                <path d="M19 10v2a7 7 0 0 1-14 0v-2" />
                <line x1="12" y1="19" x2="12" y2="23" />
              </svg>
              <span>Meeting{transcript.length ? ` (${transcript.length})` : ''}</span>
            </button>

            <span className={`header-status ${isListening ? 'live' : ''}`}>
              {isStreaming
                ? 'Streaming...'
                : isListening
                ? activeChannels.length === 2
                  ? 'Mic + Sys'
                  : isMonitorListening
                  ? 'Sys Audio'
                  : 'Mic Live'
                : activePConfig.apiKey
                ? 'Ready'
                : 'No API key'}
            </span>
          </div>
        </div>

        {/* Body split: Chat + optional Meeting Panel */}
        <div className="workspace-split">
          <div className="chat-column">
            <div className="chat-container">
              <div className="chat-area">
                {messages.length === 0 ? (
                  <div className="empty-state">
                    <img src="logo.svg" alt="Latent" className="empty-state-logo" />
                    <h2>Ready for your meeting</h2>
                    <p>
                      Listen to mic + system audio simultaneously, snap a slide with the camera button, or ask for concise replies.
                    </p>
                    <div className="suggestion-chips">
                      {MEETING_QUICK_ACTIONS.map((a) => (
                        <button
                          key={a.id}
                          className="suggestion-chip"
                          onClick={() => handleSend(a.prompt)}
                        >
                          {a.label}
                        </button>
                      ))}
                    </div>
                  </div>
                ) : (
                  <>
                    {messages.map((m, i) => (
                      <div
                        key={m.streamId || `${m.time}-${i}`}
                        className={`message ${
                          m.role === 'user'
                            ? 'user-message'
                            : m.role === 'error'
                            ? 'error-message'
                            : 'ai-message'
                        }`}
                      >
                        {m.hasImage && (
                          <div className="attached-tag">Screenshot attached</div>
                        )}
                        {m.role === 'model' ? (
                          m.text ? (
                            <>
                              <ReactMarkdown
                                remarkPlugins={[remarkGfm]}
                                components={{
                                  pre: ({ node, ...props }) => <CodeBlock {...props} />,
                                }}
                              >
                                {m.text}
                              </ReactMarkdown>
                              {m.streaming && <span className="stream-cursor" />}
                            </>
                          ) : (
                            <div className="inline-typing">
                              <div className="typing-dot" />
                              <div className="typing-dot" />
                              <div className="typing-dot" />
                            </div>
                          )
                        ) : (
                          m.text.split('\n').map((line, idx, arr) => (
                            <React.Fragment key={idx}>
                              {line}
                              {idx < arr.length - 1 && <br />}
                            </React.Fragment>
                          ))
                        )}
                        <div className="message-footer">
                          {m.time && (
                            <div className="message-timestamp">
                              {new Date(m.time).toLocaleTimeString([], {
                                hour: '2-digit',
                                minute: '2-digit',
                              })}
                            </div>
                          )}
                          {m.text && (
                            <div className="message-actions">
                              <button
                                className="message-action-btn"
                                onClick={() => handleCopyMessage(m.text)}
                                title="Copy"
                              >
                                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                                  <rect x="9" y="9" width="13" height="13" rx="2" ry="2" />
                                  <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
                                </svg>
                              </button>
                            </div>
                          )}
                        </div>
                      </div>
                    ))}
                  </>
                )}
                <div ref={chatEndRef} />
              </div>
            </div>

            {messages.length > 0 && (
              <div className="quick-actions-bar">
                {MEETING_QUICK_ACTIONS.map((a) => (
                  <button
                    key={a.id}
                    className="quick-action-pill"
                    onClick={() => handleSend(a.prompt)}
                    disabled={isStreaming}
                  >
                    {a.label}
                  </button>
                ))}
              </div>
            )}

            {/* Attached screenshot preview */}
            {attachedImage && (
              <div className="attachment-preview-bar">
                <div className="attachment-chip">
                  <img
                    src={`data:${attachedImage.mimeType};base64,${attachedImage.dataBase64}`}
                    alt="Captured screen"
                    className="attachment-thumb"
                  />
                  <div className="attachment-meta">
                    <span>Screen capture ({attachedImage.tool})</span>
                    <small>{Math.round(attachedImage.bytes / 1024)} KB PNG</small>
                  </div>
                  <button
                    className="attachment-remove"
                    onClick={() => setAttachedImage(null)}
                    title="Remove screenshot"
                  >
                    ×
                  </button>
                </div>
              </div>
            )}

            {/* Input */}
            <div className="input-container">
              <div className="input-wrapper">
                <button
                  className="input-action-btn"
                  onClick={handleCaptureScreen}
                  disabled={isCapturingScreen || isStreaming}
                  title="Capture screen / slide for vision context"
                >
                  <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                    <path d="M23 19a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4l2-3h6l2 3h4a2 2 0 0 1 2 2z" />
                    <circle cx="12" cy="13" r="4" />
                  </svg>
                </button>
                <textarea
                  ref={inputRef}
                  className="chat-input"
                  value={input}
                  onChange={(e) => setInput(e.target.value)}
                  onKeyDown={handleInputKeyDown}
                  placeholder={
                    attachedImage
                      ? 'Ask about the captured screen... (Enter to send)'
                      : 'Ask during the meeting... (Enter to send, Shift+Enter newline)'
                  }
                  rows={1}
                />
                <div className="input-actions">
                  {isStreaming ? (
                    <button
                      className="send-btn stop-btn"
                      onClick={handleStopStream}
                      title="Stop generating (Esc)"
                    >
                      <svg viewBox="0 0 24 24" fill="currentColor">
                        <rect x="6" y="6" width="12" height="12" rx="2" />
                      </svg>
                    </button>
                  ) : (
                    <button
                      className="send-btn"
                      onClick={() => handleSend()}
                      disabled={!input.trim() && !attachedImage}
                      title="Send message"
                    >
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                        <line x1="12" y1="19" x2="12" y2="5" />
                        <polyline points="5 12 12 5 19 12" />
                      </svg>
                    </button>
                  )}
                </div>
              </div>
            </div>
          </div>

          {/* ── Collapsible Meeting Panel (Transcript & Context) ── */}
          {drawerOpen && (
            <aside className="meeting-panel">
              <div className="panel-tabs">
                <button
                  className={`panel-tab ${drawerTab === 'transcript' ? 'active' : ''}`}
                  onClick={() => setDrawerTab('transcript')}
                >
                  Transcript {transcript.length > 0 && `(${transcript.length})`}
                </button>
                <button
                  className={`panel-tab ${drawerTab === 'context' ? 'active' : ''}`}
                  onClick={() => setDrawerTab('context')}
                >
                  Context
                </button>
              </div>

              {drawerTab === 'transcript' ? (
                <div className="panel-body">
                  <div className="audio-controls">
                    <div className="audio-controls-header">
                      <span className="section-label">
                        Dual Audio ({config.sttMode === 'local' ? 'Local Whisper' : 'Cloud STT'})
                      </span>
                      <button
                        className="mini-icon-btn"
                        onClick={refreshAudioSources}
                        title="Refresh audio devices"
                      >
                        ↻
                      </button>
                    </div>

                    {audioCaps?.sources?.length > 0 ? (
                      <>
                        {/* System audio monitor -> Others */}
                        <div className="channel-block">
                          <span className="channel-label others">Others (System Monitor)</span>
                          <div className="audio-row">
                            <select
                              className="panel-select channel-select"
                              value={selectedMonitorSource}
                              onChange={(e) => setSelectedMonitorSource(e.target.value)}
                              disabled={isMonitorListening || monitorSources.length === 0}
                            >
                              {monitorSources.length === 0 ? (
                                <option value="">No monitor source</option>
                              ) : (
                                monitorSources.map((src) => (
                                  <option key={src.id} value={src.id}>
                                    {src.label.replace('System audio: ', '')}
                                  </option>
                                ))
                              )}
                            </select>
                            <button
                              className={`listen-btn small ${isMonitorListening ? 'active' : ''}`}
                              onClick={() => handleToggleChannel('monitor')}
                              disabled={!selectedMonitorSource && !isMonitorListening}
                            >
                              {isMonitorListening ? 'Stop' : 'Start'}
                            </button>
                          </div>
                        </div>

                        {/* Microphone -> You */}
                        <div className="channel-block">
                          <span className="channel-label you">You (Microphone)</span>
                          <div className="audio-row">
                            <select
                              className="panel-select channel-select"
                              value={selectedMicSource}
                              onChange={(e) => setSelectedMicSource(e.target.value)}
                              disabled={isMicListening || micSources.length === 0}
                            >
                              {micSources.length === 0 ? (
                                <option value="">No mic source</option>
                              ) : (
                                micSources.map((src) => (
                                  <option key={src.id} value={src.id}>
                                    {src.label.replace('Mic: ', '')}
                                  </option>
                                ))
                              )}
                            </select>
                            <button
                              className={`listen-btn small ${isMicListening ? 'active' : ''}`}
                              onClick={() => handleToggleChannel('mic')}
                              disabled={!selectedMicSource && !isMicListening}
                            >
                              {isMicListening ? 'Stop' : 'Start'}
                            </button>
                          </div>
                        </div>

                        <button
                          className={`listen-btn ${isListening ? 'active' : ''}`}
                          onClick={handleListenBoth}
                          disabled={!isListening && !selectedMonitorSource && !selectedMicSource}
                        >
                          {isListening ? 'Stop All Audio' : 'Listen Both (Mic + System)'}
                        </button>
                      </>
                    ) : (
                      <div className="panel-note">
                        {audioCaps?.note || 'No audio sources detected.'}
                      </div>
                    )}

                    {audioStatus && <div className="panel-status">{audioStatus}</div>}
                    {audioError && <div className="panel-error">{audioError}</div>}
                  </div>

                  <label className="checkbox-row">
                    <input
                      type="checkbox"
                      checked={Boolean(config.includeTranscript)}
                      onChange={(e) =>
                        persistConfig({ ...config, includeTranscript: e.target.checked })
                      }
                    />
                    <span>Include transcript in AI prompts</span>
                  </label>

                  <div className="transcript-list">
                    {transcript.length === 0 ? (
                      <div className="panel-empty">
                        No transcript yet. Start Mic/System audio above or add a line below.
                      </div>
                    ) : (
                      transcript.map((entry) => (
                        <div key={entry.id} className="transcript-entry">
                          <div className="transcript-meta">
                            <span className={`speaker-tag ${entry.speaker === 'You' ? 'you' : 'others'}`}>
                              {entry.speaker}
                            </span>
                            {entry.time && (
                              <span className="transcript-time">
                                {new Date(entry.time).toLocaleTimeString([], {
                                  hour: '2-digit',
                                  minute: '2-digit',
                                })}
                              </span>
                            )}
                          </div>
                          <div className="transcript-text">{entry.text}</div>
                        </div>
                      ))
                    )}
                    <div ref={transcriptEndRef} />
                  </div>

                  <form className="manual-transcript-form" onSubmit={handleAddManualTranscript}>
                    <select
                      className="panel-select speaker-select"
                      value={manualSpeaker}
                      onChange={(e) => setManualSpeaker(e.target.value)}
                    >
                      <option value="Others">Others</option>
                      <option value="You">You</option>
                    </select>
                    <input
                      className="panel-input"
                      value={manualLine}
                      onChange={(e) => setManualLine(e.target.value)}
                      placeholder="Add line manually..."
                    />
                  </form>

                  {transcript.length > 0 && (
                    <button className="panel-subtle-btn" onClick={handleClearTranscript}>
                      Clear transcript
                    </button>
                  )}
                </div>
              ) : (
                <div className="panel-body">
                  <label className="section-label">Meeting Agenda / Notes</label>
                  <textarea
                    className="panel-textarea"
                    value={activeSession.context}
                    onChange={(e) => handleUpdateContext(e.target.value)}
                    placeholder="Paste meeting agenda, goals, participant names, resume bullets, or key docs..."
                  />
                  <div className="panel-note">
                    Sent automatically with every question in this meeting. Saved locally on your machine.
                  </div>
                </div>
              )}
            </aside>
          )}
        </div>
      </div>

      {/* ── Settings Panel ── */}
      {showSettings && (
        <>
          <div className="settings-overlay" onClick={() => setShowSettings(false)} />
          <div className="settings-panel">
            <div className="settings-header">
              <h2>Settings</h2>
              <button className="settings-close-btn" onClick={() => setShowSettings(false)}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <line x1="18" y1="6" x2="6" y2="18" />
                  <line x1="6" y1="6" x2="18" y2="18" />
                </svg>
              </button>
            </div>
            <div className="settings-body">
              <div className="settings-section">
                <label>AI Provider</label>
                <select
                  value={setupProvider}
                  onChange={(e) => handleSetupProviderChange(e.target.value)}
                >
                  <option value="google">Google Gemini</option>
                  <option value="openai">OpenAI</option>
                </select>
              </div>

              <div className="settings-section">
                <label>{setupProviderMeta.label}</label>
                <div className="api-input-wrapper">
                  <input
                    type={showApiKey ? 'text' : 'password'}
                    value={setupApiKey}
                    onChange={(e) => setSetupApiKey(e.target.value)}
                    placeholder="Enter your API key..."
                  />
                  <button
                    className="toggle-visibility"
                    onClick={() => setShowApiKey(!showApiKey)}
                    title="Toggle visibility"
                  >
                    {showApiKey ? (
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                        <path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24" />
                        <line x1="1" y1="1" x2="23" y2="23" />
                      </svg>
                    ) : (
                      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                        <path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z" />
                        <circle cx="12" cy="12" r="3" />
                      </svg>
                    )}
                  </button>
                </div>
                <div className="api-help">
                  Find your key in{' '}
                  <a href={setupProviderMeta.helpUrl} target="_blank" rel="noopener noreferrer">
                    {setupProviderMeta.helpText}
                  </a>
                  . {setupProviderMeta.sttNote}
                </div>
              </div>

              <div className="settings-section">
                <label>Model ID (Preset or Custom)</label>
                <input
                  className="settings-text-input"
                  value={setupCustomModel}
                  onChange={(e) => setSetupCustomModel(e.target.value)}
                  list="model-presets"
                  placeholder={setupProviderMeta.models[0].id}
                />
                <datalist id="model-presets">
                  {setupProviderMeta.models.map((m) => (
                    <option key={m.id} value={m.id}>{m.name}</option>
                  ))}
                </datalist>
              </div>

              <div className="settings-section">
                <label>Speech-to-Text Engine</label>
                <select
                  value={setupSttMode}
                  onChange={(e) => setSetupSttMode(e.target.value)}
                >
                  <option value="cloud">Cloud (Active AI Provider)</option>
                  <option value="local">Local Offline (whisper-cli)</option>
                </select>
                {setupSttMode === 'local' && (
                  <>
                    <input
                      className="settings-text-input"
                      value={setupWhisperModel}
                      onChange={(e) => setSetupWhisperModel(e.target.value)}
                      placeholder="/path/to/ggml-base.en.bin"
                    />
                    <input
                      className="settings-text-input"
                      value={setupWhisperBin}
                      onChange={(e) => setSetupWhisperBin(e.target.value)}
                      placeholder={
                        runtimeInfo?.whisperBin
                          ? `Auto-detected: ${runtimeInfo.whisperBin}`
                          : 'whisper-cli path (install whisper.cpp)'
                      }
                    />
                    <div className="panel-note">
                      Runs offline with zero API cost. Point to a GGML Whisper model file (e.g.
                      ggml-base.en.bin).
                    </div>
                  </>
                )}
              </div>

              <div className="settings-section">
                <label>Audio Chunk Interval ({setupChunkSeconds}s)</label>
                <input
                  type="range"
                  min="3"
                  max="15"
                  step="1"
                  value={setupChunkSeconds}
                  onChange={(e) => setSetupChunkSeconds(parseInt(e.target.value, 10))}
                />
              </div>

              <div className="settings-section">
                <label>Custom System Instructions (Optional)</label>
                <textarea
                  className="settings-textarea"
                  value={setupSystemPrompt}
                  onChange={(e) => setSetupSystemPrompt(e.target.value)}
                  placeholder={DEFAULT_SYSTEM_PROMPT_PLACEHOLDER}
                  rows={4}
                />
              </div>

              <div className="settings-section">
                <label>Window Opacity ({Math.round((config.opacity ?? 1) * 100)}%)</label>
                <input
                  type="range"
                  min="0.5"
                  max="1"
                  step="0.05"
                  value={config.opacity ?? 1}
                  onChange={(e) =>
                    persistConfig({ ...config, opacity: parseFloat(e.target.value) })
                  }
                />
              </div>

              {runtimeInfo && (
                <div className="settings-info-box">
                  <div>
                    <strong>Platform:</strong> {runtimeInfo.os} ({runtimeInfo.sessionType})
                  </div>
                  <div>
                    <strong>Key Storage:</strong>{' '}
                    {runtimeInfo.secretStorage === 'keychain'
                      ? 'OS Keychain (Secret Service)'
                      : 'config.json (0600 fallback)'}
                  </div>
                  <div>
                    <strong>Screen Capture:</strong>{' '}
                    {runtimeInfo.screenCaptureTool || 'None found (install grim or scrot)'}
                  </div>
                  <div>
                    <strong>Offline Whisper:</strong>{' '}
                    {runtimeInfo.whisperBin || 'Not detected on PATH'}
                  </div>
                  <div>
                    <strong>Global Shortcut:</strong> {runtimeInfo.shortcut}{' '}
                    {runtimeInfo.shortcutRegistered ? '— Active' : '— Unavailable'}
                  </div>
                  {waylandShortcutWarning && (
                    <div className="panel-note">
                      Wayland restricts apps from registering global hotkeys directly. Bind your
                      compositor shortcut to toggle Latent or run under X11/XWayland.
                    </div>
                  )}
                  {!waylandShortcutWarning && runtimeInfo.shortcutError && (
                    <div className="panel-note">{runtimeInfo.shortcutError}</div>
                  )}
                </div>
              )}

              <button className="save-btn" onClick={handleSaveSettings}>
                Save Configuration
              </button>
            </div>
          </div>
        </>
      )}
    </div>
  );
}

export default App;
