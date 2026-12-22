use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use futures_util::StreamExt;
use reqwest::{multipart, Client as HttpClient};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime};
use tokio::sync::watch;

pub const DEFAULT_SYSTEM_PROMPT: &str = "\
You are Latent, a concise real-time meeting assistant running alongside a live call.
Guidelines:
- Keep answers brief, scannable, and immediately usable while speaking.
- Prefer short bullet points and bold key phrases over long paragraphs.
- When given a meeting transcript or agenda context, ground your response in it.
- If suggesting what to say, give 1-2 natural, ready-to-speak options.";

const MAX_TRANSCRIPT_CHARS: usize = 12_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ChatMessage {
    pub role: String,
    pub text: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StreamChunkPayload {
    pub request_id: String,
    pub delta: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StreamDonePayload {
    pub request_id: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StreamErrorPayload {
    pub request_id: String,
    pub error: String,
}

/// Truncate long meeting transcripts to the most recent `max_chars` characters,
/// aligned to a newline boundary when possible so speaker lines stay intact.
pub fn truncate_transcript(transcript: &str, max_chars: usize) -> String {
    let trimmed = transcript.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }

    let skip = trimmed.chars().count() - max_chars;
    let byte_start = trimmed
        .char_indices()
        .nth(skip)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    let tail = &trimmed[byte_start..];
    if let Some(pos) = tail.find('\n') {
        format!("[...earlier transcript omitted...]\n{}", &tail[pos + 1..])
    } else {
        format!("[...earlier transcript omitted...]\n{}", tail)
    }
}

/// Combine optional custom instructions, meeting context/notes, and recent transcript.
pub fn build_system_prompt(
    custom_prompt: Option<&str>,
    meeting_context: Option<&str>,
    transcript: Option<&str>,
) -> String {
    let mut sections = vec![custom_prompt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SYSTEM_PROMPT)
        .to_string()];

    if let Some(ctx) = meeting_context.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(format!("## Meeting Context & Notes\n{}", ctx));
    }

    if let Some(tr) = transcript.map(str::trim).filter(|s| !s.is_empty()) {
        let bounded = truncate_transcript(tr, MAX_TRANSCRIPT_CHARS);
        sections.push(format!("## Recent Meeting Transcript\n{}", bounded));
    }

    sections.join("\n\n")
}

/// Sanitize history: drop empty/error entries and avoid duplicating the final user message
/// if a caller already appended it.
pub fn sanitize_history(history: &[ChatMessage], user_message: &str) -> Vec<ChatMessage> {
    let mut cleaned: Vec<ChatMessage> = history
        .iter()
        .filter(|m| {
            (m.role == "user" || m.role == "model" || m.role == "assistant")
                && !m.text.trim().is_empty()
        })
        .cloned()
        .collect();

    if let Some(last) = cleaned.last() {
        if last.role == "user" && last.text.trim() == user_message.trim() {
            cleaned.pop();
        }
    }

    cleaned
}

fn extract_gemini_text(json: &serde_json::Value) -> String {
    let mut out = String::new();
    if let Some(parts) = json["candidates"][0]["content"]["parts"].as_array() {
        for part in parts {
            if let Some(t) = part["text"].as_str() {
                out.push_str(t);
            }
        }
    }
    out
}

fn extract_openai_delta(json: &serde_json::Value) -> Option<String> {
    json["choices"][0]["delta"]["content"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Parse one complete SSE `data:` line for either provider.
/// Returns `Ok(Some(text))` for content, `Ok(None)` to skip/ignore, or `Err(true)` on `[DONE]`.
pub fn parse_sse_line(provider: &str, line: &str) -> Result<Option<String>, bool> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(None);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(None);
    };
    let payload = data.trim();
    if payload == "[DONE]" {
        return Err(true);
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(payload) else {
        return Ok(None);
    };

    if provider == "google" {
        let text = extract_gemini_text(&json);
        if text.is_empty() {
            Ok(None)
        } else {
            Ok(Some(text))
        }
    } else {
        Ok(extract_openai_delta(&json))
    }
}

pub fn build_gemini_user_parts(
    user_message: &str,
    image_base64: Option<&str>,
    image_mime: Option<&str>,
) -> Vec<serde_json::Value> {
    let mut parts = vec![serde_json::json!({ "text": user_message })];
    if let Some(data) = image_base64.map(str::trim).filter(|s| !s.is_empty()) {
        let mime = image_mime
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("image/png");
        parts.push(serde_json::json!({
            "inlineData": {
                "mimeType": mime,
                "data": data
            }
        }));
    }
    parts
}

pub fn build_openai_user_content(
    user_message: &str,
    image_base64: Option<&str>,
    image_mime: Option<&str>,
) -> serde_json::Value {
    if let Some(data) = image_base64.map(str::trim).filter(|s| !s.is_empty()) {
        let mime = image_mime
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("image/png");
        serde_json::json!([
            { "type": "text", "text": user_message },
            { "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", mime, data) } }
        ])
    } else {
        serde_json::Value::String(user_message.to_string())
    }
}

pub async fn run_ai_stream<R: Runtime>(
    app: &AppHandle<R>,
    client: &HttpClient,
    request_id: String,
    provider: &str,
    api_key: &str,
    model_name: &str,
    system_prompt: &str,
    history: &[ChatMessage],
    user_message: &str,
    image_base64: Option<&str>,
    image_mime: Option<&str>,
    mut cancel_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let clean_history = sanitize_history(history, user_message);

    let response = if provider == "google" {
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent?alt=sse",
            model_name
        );

        let mut contents = Vec::with_capacity(clean_history.len() + 1);
        for msg in &clean_history {
            contents.push(serde_json::json!({
                "role": if msg.role == "user" { "user" } else { "model" },
                "parts": [{ "text": msg.text }]
            }));
        }
        contents.push(serde_json::json!({
            "role": "user",
            "parts": build_gemini_user_parts(user_message, image_base64, image_mime)
        }));

        let body = serde_json::json!({
            "systemInstruction": {
                "parts": [{ "text": system_prompt }]
            },
            "contents": contents
        });

        client
            .post(url)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Network error contacting Google Gemini: {}", e))?
    } else if provider == "openai" {
        let url = "https://api.openai.com/v1/chat/completions";
        let system_role = if model_name.starts_with("o1") || model_name.starts_with("o3") {
            "developer"
        } else {
            "system"
        };

        let mut messages = Vec::with_capacity(clean_history.len() + 2);
        messages.push(serde_json::json!({
            "role": system_role,
            "content": system_prompt
        }));
        for msg in &clean_history {
            messages.push(serde_json::json!({
                "role": if msg.role == "user" { "user" } else { "assistant" },
                "content": msg.text
            }));
        }
        messages.push(serde_json::json!({
            "role": "user",
            "content": build_openai_user_content(user_message, image_base64, image_mime)
        }));

        let body = serde_json::json!({
            "model": model_name,
            "messages": messages,
            "stream": true
        });

        client
            .post(url)
            .bearer_auth(api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Network error contacting OpenAI: {}", e))?
    } else {
        return Err(format!("Unsupported provider: {}", provider));
    };

    if !response.status().is_success() {
        let status = response.status();
        let err_text = response.text().await.unwrap_or_default();
        return Err(format!(
            "{} API error ({}): {}",
            if provider == "google" {
                "Google"
            } else {
                "OpenAI"
            },
            status,
            err_text
        ));
    }

    let mut byte_stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();

    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    break;
                }
            }
            next = byte_stream.next() => {
                let Some(chunk_res) = next else {
                    break;
                };
                let chunk = chunk_res.map_err(|e| format!("Stream read error: {}", e))?;
                buffer.extend_from_slice(&chunk);

                while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
                    let line_bytes: Vec<u8> = buffer.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&line_bytes);
                    match parse_sse_line(provider, &line) {
                        Ok(Some(delta)) => {
                            let _ = app.emit(
                                "ai-stream-chunk",
                                StreamChunkPayload {
                                    request_id: request_id.clone(),
                                    delta,
                                },
                            );
                        }
                        Ok(None) => {}
                        Err(_done) => {
                            let _ = app.emit(
                                "ai-stream-done",
                                StreamDonePayload { request_id },
                            );
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    // Flush any remaining trailing line without newline.
    if !buffer.is_empty() && !*cancel_rx.borrow() {
        let line = String::from_utf8_lossy(&buffer);
        if let Ok(Some(delta)) = parse_sse_line(provider, &line) {
            let _ = app.emit(
                "ai-stream-chunk",
                StreamChunkPayload {
                    request_id: request_id.clone(),
                    delta,
                },
            );
        }
    }

    let _ = app.emit("ai-stream-done", StreamDonePayload { request_id });
    Ok(())
}

/// Transcribe a WAV audio chunk using either OpenAI Whisper or Gemini inline audio.
pub async fn transcribe_wav(
    client: &HttpClient,
    provider: &str,
    api_key: &str,
    model_name: &str,
    wav_bytes: Vec<u8>,
) -> Result<String, String> {
    if provider == "openai" {
        let part = multipart::Part::bytes(wav_bytes)
            .file_name("chunk.wav")
            .mime_str("audio/wav")
            .map_err(|e| e.to_string())?;
        let form = multipart::Form::new()
            .text("model", "whisper-1")
            .part("file", part);

        let resp = client
            .post("https://api.openai.com/v1/audio/transcriptions")
            .bearer_auth(api_key)
            .multipart(form)
            .send()
            .await
            .map_err(|e| format!("Transcription request failed: {}", e))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            return Err(format!("OpenAI Whisper error ({}): {}", status, err_text));
        }

        let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        Ok(json["text"].as_str().unwrap_or("").trim().to_string())
    } else if provider == "google" {
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            model_name
        );
        let b64 = BASE64.encode(&wav_bytes);
        let body = serde_json::json!({
            "contents": [{
                "role": "user",
                "parts": [
                    {
                        "text": "Transcribe the speech in this audio accurately. Output only the spoken words with punctuation. If there is only silence or background noise, output an empty string."
                    },
                    {
                        "inlineData": {
                            "mimeType": "audio/wav",
                            "data": b64
                        }
                    }
                ]
            }]
        });

        let resp = client
            .post(url)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Gemini transcription failed: {}", e))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let err_text = resp.text().await.unwrap_or_default();
            return Err(format!("Gemini transcription error ({}): {}", status, err_text));
        }

        let json: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
        Ok(extract_gemini_text(&json).trim().to_string())
    } else {
        Err(format!("Unsupported STT provider: {}", provider))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_history_drops_errors_and_deduplicates_last_user_msg() {
        let history = vec![
            ChatMessage {
                role: "user".into(),
                text: "Hi".into(),
            },
            ChatMessage {
                role: "error".into(),
                text: "Error: timeout".into(),
            },
            ChatMessage {
                role: "model".into(),
                text: "Hello!".into(),
            },
            ChatMessage {
                role: "user".into(),
                text: "Summarize this".into(),
            },
        ];

        let cleaned = sanitize_history(&history, "Summarize this");
        assert_eq!(cleaned.len(), 2);
        assert_eq!(cleaned[0].text, "Hi");
        assert_eq!(cleaned[1].text, "Hello!");
    }

    #[test]
    fn parse_sse_line_handles_openai_and_gemini() {
        let oai = r#"data: {"choices":[{"delta":{"content":"Hello"}}]}"#;
        assert_eq!(parse_sse_line("openai", oai), Ok(Some("Hello".into())));
        assert_eq!(parse_sse_line("openai", "data: [DONE]"), Err(true));

        let gem = r#"data: {"candidates":[{"content":{"parts":[{"text":"World"}]}}]}"#;
        assert_eq!(parse_sse_line("google", gem), Ok(Some("World".into())));
        assert_eq!(parse_sse_line("google", ": keep-alive"), Ok(None));
    }

    #[test]
    fn truncate_transcript_keeps_recent_lines() {
        let tr = "You: line one\nOthers: line two\nYou: line three";
        let out = truncate_transcript(tr, 25);
        assert!(out.contains("line three"));
        assert!(out.contains("omitted"));
        assert!(!out.contains("line one"));
    }

    #[test]
    fn multimodal_builders_attach_base64_images() {
        let g_parts = build_gemini_user_parts("What's on this slide?", Some("AAAA"), Some("image/png"));
        assert_eq!(g_parts.len(), 2);
        assert_eq!(g_parts[1]["inlineData"]["mimeType"], "image/png");
        assert_eq!(g_parts[1]["inlineData"]["data"], "AAAA");

        let oai_text_only = build_openai_user_content("Hello", None, None);
        assert!(oai_text_only.is_string());

        let oai_img = build_openai_user_content("Read slide", Some("BBBB"), Some("image/png"));
        assert!(oai_img.is_array());
        assert_eq!(oai_img[1]["image_url"]["url"], "data:image/png;base64,BBBB");
    }
}
