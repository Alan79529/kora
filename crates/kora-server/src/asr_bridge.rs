//! Proxy to a local whisper-cs-asr server, with Kora's domain glossary injected.

use std::collections::HashSet;
use std::time::Duration;

use axum::extract::multipart::MultipartRejection;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Json, Multipart, State};
use axum::routing::{get, post};
use axum::Router;
use kora_core::{NoteDetail, NoteInput, DEFAULT_GLOSSARY_TOKENS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{blank_owned, blank_ref, read_multipart, ApiError, AppState};

const HEALTH_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/asr/health", get(asr_health))
        .route("/v1/asr/stream-url", get(asr_stream_url))
        .route("/v1/asr/transcribe", post(transcribe))
        .route("/v1/asr/feedback", post(feedback))
}

async fn asr_health(State(state): State<AppState>) -> Json<AsrHealthBody> {
    let asr_server_url = crate::live_asr_url(&state);
    let base = asr_base(&asr_server_url);
    let url = format!("{base}/health");
    match state
        .local_http
        .get(&url)
        .timeout(HEALTH_TIMEOUT)
        .send()
        .await
    {
        Ok(response) => {
            let reachable = response.status().is_success();
            let bytes = response.bytes().await.unwrap_or_default();
            Json(AsrHealthBody {
                reachable,
                asr_ws_url: crate::asr_websocket_url(&asr_server_url),
                asr_server_url,
                upstream: Some(parse_upstream(&bytes)),
            })
        }
        Err(_) => Json(AsrHealthBody {
            reachable: false,
            asr_ws_url: crate::asr_websocket_url(&asr_server_url),
            asr_server_url,
            upstream: None,
        }),
    }
}

#[allow(clippy::unused_async)]
async fn asr_stream_url(State(state): State<AppState>) -> Json<StreamUrlBody> {
    let asr_server_url = crate::live_asr_url(&state);
    Json(StreamUrlBody {
        asr_ws_url: crate::asr_websocket_url(&asr_server_url),
        asr_server_url,
    })
}

async fn transcribe(
    State(state): State<AppState>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<TranscribeBody>, ApiError> {
    let multipart = multipart.map_err(|err| ApiError::bad_request(err.to_string()))?;
    let form = read_multipart(multipart, "audio.wav").await?;
    let file = form
        .file
        .ok_or_else(|| ApiError::bad_request("multipart field file is required"))?;
    if file.bytes.is_empty() {
        return Err(ApiError::bad_request("audio file is empty"));
    }
    let space = blank_owned(form.fields.get("space").cloned());
    let glossary = {
        let engine = std::sync::Arc::clone(&state.engine);
        let glossary_space = space.clone();
        crate::block(move || {
            engine.export_glossary(glossary_space.as_deref(), DEFAULT_GLOSSARY_TOKENS)
        })
        .await?
    };
    let user_prompt = form.fields.get("prompt").map(String::as_str).unwrap_or("");
    let glossary_used = merge_prompts(&glossary.prompt, user_prompt);
    let speaker_profile =
        blank_ref(form.fields.get("speaker_profile").map(String::as_str)).map(ToOwned::to_owned);
    let denoise = blank_ref(form.fields.get("denoise").map(String::as_str)).map(ToOwned::to_owned);
    let language =
        blank_ref(form.fields.get("language").map(String::as_str)).map(ToOwned::to_owned);
    let base = asr_base(&crate::live_asr_url(&state));
    let upstream = forward_transcription(
        &state,
        &base,
        file,
        &glossary_used,
        speaker_profile.as_deref(),
        denoise.as_deref(),
        language.as_deref(),
    )
    .await?;
    let transcript = transcript_from(&upstream);
    let saved_note = if flag_true(form.fields.get("save_as_note").map(String::as_str))
        && !transcript.is_empty()
    {
        Some({
            let engine = std::sync::Arc::clone(&state.engine);
            let fields = form.fields.clone();
            let transcript = transcript.clone();
            let space = space.clone();
            crate::block(move || save_voice_note(&engine, &fields, &transcript, space.as_deref()))
                .await?
        })
    } else {
        None
    };
    Ok(Json(TranscribeBody {
        transcript,
        glossary_used,
        saved_note,
        upstream,
    }))
}

async fn feedback(
    State(state): State<AppState>,
    body: Result<Json<FeedbackBody>, JsonRejection>,
) -> Result<Json<FeedbackResponse>, ApiError> {
    let Json(body) = body.map_err(|err| ApiError::bad_request(err.to_string()))?;
    let base = asr_base(&crate::live_asr_url(&state));
    let url = format!("{base}/v1/feedback");
    let response = state
        .local_http
        .post(&url)
        .json(&body)
        .send()
        .await
        .map_err(|err| unreachable(&base, &err))?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| unreachable(&base, &err))?;
    if !status.is_success() {
        return Err(upstream_status(&base, status.as_u16(), &bytes));
    }
    Ok(Json(FeedbackResponse {
        ok: true,
        upstream: parse_upstream(&bytes),
    }))
}

async fn forward_transcription(
    state: &AppState,
    base: &str,
    file: crate::UploadedFile,
    prompt: &str,
    speaker_profile: Option<&str>,
    denoise: Option<&str>,
    language: Option<&str>,
) -> Result<Value, ApiError> {
    let mut part = reqwest::multipart::Part::bytes(file.bytes).file_name(file.name);
    if let Some(content_type) = file
        .content_type
        .as_deref()
        .filter(|value| simple_mime(value))
    {
        part = part
            .mime_str(content_type)
            .map_err(|err| ApiError::bad_request(format!("invalid audio content type: {err}")))?;
    }
    let mut form = reqwest::multipart::Form::new().part("file", part);
    form = form.text("response_format", "verbose_json");
    if !prompt.is_empty() {
        form = form.text("prompt", prompt.to_string());
    }
    if let Some(value) = speaker_profile {
        form = form.text("speaker_profile", value.to_string());
    }
    if let Some(value) = denoise {
        form = form.text("denoise", value.to_string());
    }
    if let Some(value) = language {
        form = form.text("language", value.to_string());
    }
    let url = format!("{base}/v1/audio/transcriptions");
    let response = state
        .local_http
        .post(&url)
        .multipart(form)
        .send()
        .await
        .map_err(|err| unreachable(base, &err))?;
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| unreachable(base, &err))?;
    if !status.is_success() {
        return Err(upstream_status(base, status.as_u16(), &bytes));
    }
    parse_json_body(base, &bytes)
}

fn save_voice_note(
    engine: &kora_core::KoraEngine,
    fields: &std::collections::HashMap<String, String>,
    transcript: &str,
    space: Option<&str>,
) -> Result<NoteDetail, kora_core::KoraError> {
    let input = NoteInput {
        title: voice_title(fields.get("title").map(String::as_str), transcript),
        body: transcript.to_string(),
        space: space.unwrap_or("general").to_string(),
        tags: Vec::new(),
        source: "voice".to_string(),
    };
    let record = engine.create_note(&input)?;
    engine.get_note(&record.id)
}

fn unreachable(base: &str, err: &reqwest::Error) -> ApiError {
    ApiError::bad_gateway(
        "asr_unreachable",
        format!("Local whisper-cs-asr server unreachable at {base}: {err}"),
    )
}

fn upstream_status(base: &str, status: u16, bytes: &[u8]) -> ApiError {
    let detail = String::from_utf8_lossy(bytes);
    ApiError::bad_gateway(
        "asr_upstream",
        format!(
            "whisper-cs-asr returned HTTP {status} at {base}: {}",
            clip(&detail, 500)
        ),
    )
}

fn asr_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

fn merge_prompts(glossary_prompt: &str, user_prompt: &str) -> String {
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    for piece in glossary_prompt.split(',').chain(user_prompt.split(',')) {
        let term = piece.trim();
        if term.is_empty() {
            continue;
        }
        if seen.insert(term.to_lowercase()) {
            parts.push(term.to_string());
        }
    }
    parts.join(", ")
}

fn flag_true(value: Option<&str>) -> bool {
    matches!(
        value.unwrap_or("").trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn voice_title(explicit: Option<&str>, transcript: &str) -> String {
    let chosen = blank_ref(explicit).unwrap_or_else(|| {
        transcript
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("Voice note")
    });
    let one_line = chosen.trim().replace(['\n', '\r', '\0'], " ");
    let short: String = one_line.chars().take(120).collect();
    let short = short.trim().to_string();
    if short.is_empty() {
        "Voice note".to_string()
    } else {
        short
    }
}

fn transcript_from(value: &Value) -> String {
    if let Some(text) = value.get("text").and_then(Value::as_str) {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(segments) = value.get("segments").and_then(Value::as_array) {
        let joined = segments
            .iter()
            .filter_map(|segment| segment.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("")
        .to_string()
}

fn parse_upstream(bytes: &[u8]) -> Value {
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(bytes).unwrap_or_else(|_| {
        json!({
            "raw": clip(&String::from_utf8_lossy(bytes), 2000)
        })
    })
}

fn parse_json_body(base: &str, bytes: &[u8]) -> Result<Value, ApiError> {
    if bytes.is_empty() {
        return Err(ApiError::bad_gateway(
            "asr_upstream",
            format!("whisper-cs-asr returned empty body at {base}"),
        ));
    }
    serde_json::from_slice(bytes).map_err(|err| {
        ApiError::bad_gateway(
            "asr_upstream",
            format!(
                "whisper-cs-asr returned malformed JSON at {base}: {}",
                clip(&err.to_string(), 200)
            ),
        )
    })
}

fn clip(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn simple_mime(value: &str) -> bool {
    let Some((left, right)) = value.split_once('/') else {
        return false;
    };
    token(left) && token(right)
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '!' | '#' | '$' | '&' | '^' | '_' | '.' | '+' | '-')
        })
}

#[derive(Serialize)]
struct AsrHealthBody {
    reachable: bool,
    asr_server_url: String,
    asr_ws_url: String,
    upstream: Option<Value>,
}

#[derive(Serialize)]
struct StreamUrlBody {
    asr_ws_url: String,
    asr_server_url: String,
}

#[derive(Serialize)]
struct TranscribeBody {
    transcript: String,
    glossary_used: String,
    saved_note: Option<NoteDetail>,
    upstream: Value,
}

#[derive(Debug, Deserialize, Serialize)]
struct FeedbackBody {
    asr_raw: String,
    user_corrected: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speaker_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    domain: Option<String>,
}

#[derive(Serialize)]
struct FeedbackResponse {
    ok: bool,
    upstream: Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_glossary_and_user_prompt_without_duplicates() {
        assert_eq!(
            merge_prompts("ZXCVBN, MEC", "mec, custom-term"),
            "ZXCVBN, MEC, custom-term"
        );
        assert_eq!(merge_prompts("", "  "), "");
        assert_eq!(merge_prompts("", "only-user"), "only-user");
    }
}
