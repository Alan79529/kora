//! Proxy to a local whisper-cs-asr server, with Kora's domain glossary injected.

use std::collections::HashSet;
use std::time::Duration;

use axum::extract::multipart::MultipartRejection;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Json, Multipart, Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::Router;
use kora_core::{NoteDetail, NoteInput, VoiceNoteMetaInput};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{blank_owned, blank_ref, read_multipart, ApiError, AppState, UploadedFile};

const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const SWITCH_TIMEOUT: Duration = Duration::from_secs(60);
const SPEAKERS_LIST_TIMEOUT: Duration = Duration::from_secs(3);
const SPEAKERS_ENROLL_TIMEOUT: Duration = Duration::from_secs(30);
const SPEAKERS_DELETE_TIMEOUT: Duration = Duration::from_secs(5);
const FEEDBACK_HOTWORDS_TIMEOUT: Duration = Duration::from_millis(400);
const CONTEXT_GLOSSARY_TOKENS: usize = 200;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/asr/health", get(asr_health))
        .route("/v1/asr/stream-url", get(asr_stream_url))
        .route("/v1/asr/switch", post(asr_switch))
        .route("/v1/asr/transcribe", post(transcribe))
        .route("/v1/asr/feedback", post(feedback))
        .route("/v1/asr/speakers", get(list_speakers))
        .route("/v1/asr/speakers/enroll", post(enroll_speaker))
        .route("/v1/asr/speakers/{name}", delete(delete_speaker))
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
            let reachable = response.status().is_success()
                || response.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE;
            let bytes = response.bytes().await.unwrap_or_default();
            let upstream = parse_upstream(&bytes);
            Json(AsrHealthBody::from_upstream(
                reachable,
                asr_server_url,
                Some(upstream),
            ))
        }
        Err(_) => Json(AsrHealthBody::from_upstream(false, asr_server_url, None)),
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

async fn asr_switch(
    State(state): State<AppState>,
    body: Result<Json<SwitchBody>, JsonRejection>,
) -> Result<Json<SwitchResponse>, ApiError> {
    let Json(body) = body.map_err(|err| ApiError::bad_request(err.to_string()))?;
    let model_path = body.model_path.trim().to_string();
    if model_path.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "asr_bad_request",
            "model_path is required",
        ));
    }
    let model_name = blank_owned(body.model_name);
    let base = asr_base(&crate::live_asr_url(&state));
    let url = format!("{base}/v1/models/switch");
    let mut payload = json!({ "model_path": model_path });
    if let Some(name) = model_name {
        payload["model_name"] = json!(name);
    }
    let response = state
        .local_http
        .post(&url)
        .timeout(SWITCH_TIMEOUT)
        .json(&payload)
        .send()
        .await
        .map_err(|_| asr_unreachable())?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|_| asr_unreachable())?;
    if status.is_success() {
        let upstream = parse_json_body(&bytes)?;
        return Ok(Json(SwitchResponse {
            ok: true,
            model: json_opt_string(&upstream, "model"),
            model_path: json_opt_string(&upstream, "model_path"),
            vram_mb: json_opt_f64(&upstream, "vram_mb"),
            upstream,
        }));
    }
    Err(map_switch_status(status.as_u16()))
}

async fn list_speakers(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let base = asr_base(&crate::live_asr_url(&state));
    proxy_json(
        &state,
        reqwest::Method::GET,
        &format!("{base}/v1/speakers"),
        SPEAKERS_LIST_TIMEOUT,
    )
    .await
}

async fn enroll_speaker(
    State(state): State<AppState>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<Value>, ApiError> {
    let multipart = multipart.map_err(|err| ApiError::bad_request(err.to_string()))?;
    let form = read_enroll_multipart(multipart).await?;
    let name = form.name.trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad_request("speaker name is required"));
    }
    if !is_valid_speaker_name(&name) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "speaker_invalid_name",
            "Speaker profile name must use ASCII letters, digits, hyphens, or underscores",
        ));
    }
    let files: Vec<UploadedFile> = form
        .files
        .into_iter()
        .filter(|file| !file.bytes.is_empty())
        .collect();
    if files.is_empty() {
        return Err(ApiError::bad_request(
            "enrollment requires at least one audio file",
        ));
    }
    let base = asr_base(&crate::live_asr_url(&state));
    let url = format!("{base}/v1/speakers/enroll");
    let mut outbound = reqwest::multipart::Form::new().text("name", name);
    if files.len() == 1 {
        let file = files.into_iter().next().expect("one file");
        outbound = outbound.part("file", audio_part(file)?);
    } else {
        for file in files {
            outbound = outbound.part("files", audio_part(file)?);
        }
    }
    let response = state
        .local_http
        .post(&url)
        .timeout(SPEAKERS_ENROLL_TIMEOUT)
        .multipart(outbound)
        .send()
        .await
        .map_err(|_| asr_unreachable())?;
    finish_proxy_response(response).await
}

async fn delete_speaker(
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("speaker name is required"));
    }
    let base = asr_base(&crate::live_asr_url(&state));
    let url = format!("{base}/v1/speakers/{}", percent_encode(trimmed));
    proxy_json(
        &state,
        reqwest::Method::DELETE,
        &url,
        SPEAKERS_DELETE_TIMEOUT,
    )
    .await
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
    let active_doc_id = blank_owned(form.fields.get("active_doc_id").cloned());
    let user_prompt = form.fields.get("prompt").map(String::as_str).unwrap_or("");
    let user_hotwords = form
        .fields
        .get("hotwords")
        .map(String::as_str)
        .unwrap_or("");
    let speaker_profile =
        blank_ref(form.fields.get("speaker_profile").map(String::as_str)).map(ToOwned::to_owned);
    let denoise = blank_ref(form.fields.get("denoise").map(String::as_str)).map(ToOwned::to_owned);
    let language =
        blank_ref(form.fields.get("language").map(String::as_str)).map(ToOwned::to_owned);
    let glossary_postprocess =
        glossary_postprocess_flag(form.fields.get("glossary_postprocess").map(String::as_str));
    let base = asr_base(&crate::live_asr_url(&state));
    let feedback_hotwords = fetch_feedback_hotwords(&state, &base).await;
    let glossary = {
        let engine = std::sync::Arc::clone(&state.engine);
        let glossary_space = space.clone();
        let glossary_doc = active_doc_id.clone();
        crate::block(move || {
            engine.export_glossary_for_context(
                glossary_space.as_deref(),
                glossary_doc.as_deref(),
                &feedback_hotwords,
                CONTEXT_GLOSSARY_TOKENS,
            )
        })
        .await?
    };
    let glossary_used = merge_prompts(&glossary.prompt, user_prompt);
    let hotwords_used = merge_hotwords(&glossary.hotwords, user_hotwords);
    let upstream = forward_transcription(
        &state,
        &base,
        file,
        TranscriptionForward {
            prompt: &glossary_used,
            hotwords: &hotwords_used,
            glossary_postprocess,
            speaker_profile: speaker_profile.as_deref(),
            denoise: denoise.as_deref(),
            language: language.as_deref(),
        },
    )
    .await?;
    let transcript = transcript_from(&upstream);
    let asr_model = json_opt_string(&upstream, "model");
    let speaker_diagnostics = speaker_diagnostics_from(&upstream);
    let saved_note = if flag_true(form.fields.get("save_as_note").map(String::as_str))
        && !transcript.is_empty()
    {
        Some({
            let engine = std::sync::Arc::clone(&state.engine);
            let fields = form.fields.clone();
            let transcript = transcript.clone();
            let space = space.clone();
            let asr_model = asr_model.clone().unwrap_or_default();
            let speaker_profile = speaker_profile.clone().unwrap_or_default();
            let prompt_used = glossary_used.clone();
            crate::block(move || {
                save_voice_note(
                    &engine,
                    &fields,
                    &transcript,
                    space.as_deref(),
                    &asr_model,
                    &speaker_profile,
                    &prompt_used,
                )
            })
            .await?
        })
    } else {
        None
    };
    Ok(Json(TranscribeBody {
        transcript,
        glossary_used,
        hotwords_used,
        asr_model,
        speaker_diagnostics,
        saved_note,
        upstream,
    }))
}

async fn feedback(
    State(state): State<AppState>,
    body: Result<Json<FeedbackBody>, JsonRejection>,
) -> Result<Json<FeedbackResponse>, ApiError> {
    let Json(body) = body.map_err(|err| ApiError::bad_request(err.to_string()))?;
    let doc_id = blank_owned(body.doc_id.clone());
    let outbound = UpstreamFeedback {
        asr_raw: body.asr_raw,
        user_corrected: body.user_corrected,
        speaker_profile: body.speaker_profile,
        domain: body.domain,
        prompt_used: body.prompt_used,
    };
    let base = asr_base(&crate::live_asr_url(&state));
    let url = format!("{base}/v1/feedback");
    let response = state
        .local_http
        .post(&url)
        .json(&outbound)
        .send()
        .await
        .map_err(|_| asr_unreachable())?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|_| asr_unreachable())?;
    if !status.is_success() {
        return Err(map_asr_status(status.as_u16()));
    }
    if let Some(doc_id) = doc_id {
        let engine = std::sync::Arc::clone(&state.engine);
        let _ = crate::block(move || {
            let _ = engine.mark_voice_feedback_sent(&doc_id);
            Ok(())
        })
        .await;
    }
    Ok(Json(FeedbackResponse {
        ok: true,
        upstream: parse_upstream(&bytes),
    }))
}

struct TranscriptionForward<'a> {
    prompt: &'a str,
    hotwords: &'a str,
    glossary_postprocess: bool,
    speaker_profile: Option<&'a str>,
    denoise: Option<&'a str>,
    language: Option<&'a str>,
}

async fn forward_transcription(
    state: &AppState,
    base: &str,
    file: UploadedFile,
    fields: TranscriptionForward<'_>,
) -> Result<Value, ApiError> {
    let part = audio_part(file)?;
    let mut form = reqwest::multipart::Form::new().part("file", part);
    form = form.text("response_format", "verbose_json");
    if !fields.prompt.is_empty() {
        form = form.text("prompt", fields.prompt.to_string());
    }
    if !fields.hotwords.is_empty() {
        form = form.text("hotwords", fields.hotwords.to_string());
    }
    form = form.text(
        "glossary_postprocess",
        if fields.glossary_postprocess {
            "true"
        } else {
            "false"
        },
    );
    if let Some(value) = fields.speaker_profile {
        form = form.text("speaker_profile", value.to_string());
    }
    if let Some(value) = fields.denoise {
        form = form.text("denoise", value.to_string());
    }
    if let Some(value) = fields.language {
        form = form.text("language", value.to_string());
    }
    let url = format!("{base}/v1/audio/transcriptions");
    let response = state
        .local_http
        .post(&url)
        .multipart(form)
        .send()
        .await
        .map_err(|_| asr_unreachable())?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|_| asr_unreachable())?;
    if !status.is_success() {
        return Err(map_transcribe_status(status.as_u16()));
    }
    parse_json_body(&bytes)
}

async fn fetch_feedback_hotwords(state: &AppState, base: &str) -> Vec<String> {
    let url = format!("{base}/v1/feedback/hotwords?limit=50");
    let Ok(response) = state
        .local_http
        .get(&url)
        .timeout(FEEDBACK_HOTWORDS_TIMEOUT)
        .send()
        .await
    else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(bytes) = response.bytes().await else {
        return Vec::new();
    };
    hotwords_from_feedback_payload(&parse_upstream(&bytes))
}

fn hotwords_from_feedback_payload(value: &Value) -> Vec<String> {
    if let Some(terms) = value.get("terms").and_then(Value::as_array) {
        return terms
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|term| !term.is_empty())
            .map(ToOwned::to_owned)
            .collect();
    }
    value
        .get("hotwords_string")
        .and_then(Value::as_str)
        .map(split_hotword_terms)
        .unwrap_or_default()
}

async fn proxy_json(
    state: &AppState,
    method: reqwest::Method,
    url: &str,
    timeout: Duration,
) -> Result<Json<Value>, ApiError> {
    let response = state
        .local_http
        .request(method, url)
        .timeout(timeout)
        .send()
        .await
        .map_err(|_| asr_unreachable())?;
    finish_proxy_response(response).await
}

async fn finish_proxy_response(response: reqwest::Response) -> Result<Json<Value>, ApiError> {
    let status = response.status();
    let bytes = response.bytes().await.map_err(|_| asr_unreachable())?;
    if !status.is_success() {
        return Err(map_asr_status(status.as_u16()));
    }
    Ok(Json(parse_json_body(&bytes)?))
}

fn save_voice_note(
    engine: &kora_core::KoraEngine,
    fields: &std::collections::HashMap<String, String>,
    transcript: &str,
    space: Option<&str>,
    asr_model: &str,
    speaker_profile: &str,
    prompt_used: &str,
) -> Result<NoteDetail, kora_core::KoraError> {
    let input = NoteInput {
        title: voice_title(fields.get("title").map(String::as_str), transcript),
        body: transcript.to_string(),
        space: space.unwrap_or("general").to_string(),
        tags: Vec::new(),
        source: "voice".to_string(),
    };
    let record = engine.create_note(&input)?;
    engine.set_voice_meta(
        &record.id,
        &VoiceNoteMetaInput {
            asr_raw: transcript.to_string(),
            asr_model: asr_model.to_string(),
            speaker_profile: speaker_profile.to_string(),
            prompt_used: prompt_used.to_string(),
        },
    )?;
    engine.get_note(&record.id)
}

fn asr_unreachable() -> ApiError {
    ApiError::bad_gateway("asr_unreachable", "Local voice engine is unreachable")
}

fn map_switch_status(status: u16) -> ApiError {
    match status {
        404 | 405 | 501 => ApiError::not_implemented(
            "switch_unsupported",
            "Local voice engine does not support model switching",
        ),
        400 => ApiError::new(
            StatusCode::BAD_REQUEST,
            "asr_bad_request",
            "Invalid model switch request",
        ),
        429 => ApiError::too_many_requests("asr_busy", "Local voice engine is busy"),
        503 => ApiError::service_unavailable("asr_loading", "Local voice engine is still loading"),
        _ => ApiError::bad_gateway("asr_upstream", "Local voice engine returned an error"),
    }
}

fn map_transcribe_status(status: u16) -> ApiError {
    match status {
        429 => ApiError::too_many_requests("asr_busy", "Local voice engine is busy"),
        503 => ApiError::service_unavailable("asr_loading", "Local voice engine is still loading"),
        404 => ApiError::new(
            StatusCode::NOT_FOUND,
            "speaker_not_found",
            "Speaker profile was not found",
        ),
        400 => ApiError::new(
            StatusCode::BAD_REQUEST,
            "asr_bad_request",
            "Invalid transcription request",
        ),
        _ => ApiError::bad_gateway("asr_upstream", "Local voice engine returned an error"),
    }
}

fn is_valid_speaker_name(name: &str) -> bool {
    let len = name.len();
    (1..=64).contains(&len)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn map_asr_status(status: u16) -> ApiError {
    match status {
        429 => ApiError::too_many_requests("asr_busy", "Local voice engine is busy"),
        503 => ApiError::service_unavailable("asr_loading", "Local voice engine is still loading"),
        404 => ApiError::new(
            StatusCode::NOT_FOUND,
            "speaker_not_found",
            "Speaker profile was not found",
        ),
        400 => ApiError::new(
            StatusCode::BAD_REQUEST,
            "asr_bad_request",
            "Invalid voice engine request",
        ),
        _ => ApiError::bad_gateway("asr_upstream", "Local voice engine returned an error"),
    }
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

fn merge_hotwords(glossary_hotwords: &str, user_hotwords: &str) -> String {
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    for term in split_hotword_terms(glossary_hotwords)
        .into_iter()
        .chain(split_hotword_terms(user_hotwords))
    {
        if seen.insert(term.to_lowercase()) {
            parts.push(term);
        }
    }
    parts.join(" ")
}

fn split_hotword_terms(raw: &str) -> Vec<String> {
    raw.split(|ch: char| ch.is_whitespace() || ch == ',')
        .map(str::trim)
        .filter(|term| !term.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn glossary_postprocess_flag(value: Option<&str>) -> bool {
    match value.map(str::trim).filter(|item| !item.is_empty()) {
        None => true,
        Some(item) => flag_true(Some(item)),
    }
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

fn sanitize_transcript(raw: &str) -> String {
    raw.replace('\u{FFFD}', "").trim().to_string()
}

fn transcript_from(value: &Value) -> String {
    if let Some(text) = value.get("text").and_then(Value::as_str) {
        let cleaned = sanitize_transcript(text);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    if let Some(segments) = value.get("segments").and_then(Value::as_array) {
        let joined = segments
            .iter()
            .filter_map(|segment| segment.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        let cleaned = sanitize_transcript(&joined);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    value
        .as_str()
        .map(sanitize_transcript)
        .filter(|text| !text.is_empty())
        .unwrap_or_default()
}

fn speaker_diagnostics_from(upstream: &Value) -> Option<SpeakerDiagnostics> {
    let kept = json_opt_i64(upstream, "speaker_segments_kept");
    let rejected = json_opt_i64(upstream, "speaker_segments_rejected");
    let mean_similarity = json_opt_f64(upstream, "speaker_mean_similarity");
    if kept.is_none() && rejected.is_none() && mean_similarity.is_none() {
        None
    } else {
        Some(SpeakerDiagnostics {
            kept,
            rejected,
            mean_similarity,
        })
    }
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

fn parse_json_body(bytes: &[u8]) -> Result<Value, ApiError> {
    if bytes.is_empty() {
        return Err(ApiError::bad_gateway(
            "asr_upstream",
            "Local voice engine returned an invalid response",
        ));
    }
    serde_json::from_slice(bytes).map_err(|_| {
        ApiError::bad_gateway(
            "asr_upstream",
            "Local voice engine returned an invalid response",
        )
    })
}

fn clip(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn json_opt_string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
}

fn json_opt_bool(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

fn json_opt_f64(value: &Value, key: &str) -> Option<f64> {
    value.get(key).and_then(|item| {
        item.as_f64()
            .or_else(|| item.as_u64().map(|n| n as f64))
            .or_else(|| item.as_i64().map(|n| n as f64))
    })
}

fn json_opt_i64(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(|item| {
        item.as_i64()
            .or_else(|| item.as_u64().and_then(|n| i64::try_from(n).ok()))
            .or_else(|| item.as_f64().map(|n| n as i64))
    })
}

fn audio_part(file: UploadedFile) -> Result<reqwest::multipart::Part, ApiError> {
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
    Ok(part)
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

fn percent_encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

struct EnrollForm {
    name: String,
    files: Vec<UploadedFile>,
}

async fn read_enroll_multipart(mut multipart: Multipart) -> Result<EnrollForm, ApiError> {
    let mut name = String::new();
    let mut files = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?
    {
        let field_name = field.name().unwrap_or("").to_string();
        if field_name.is_empty() {
            let _ = field.bytes().await;
            continue;
        }
        if field_name == "file" || field_name == "files" {
            let filename = field
                .file_name()
                .map(ToOwned::to_owned)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "enroll.wav".to_string());
            let content_type = field.content_type().map(ToOwned::to_owned);
            let bytes = field
                .bytes()
                .await
                .map_err(|err| ApiError::bad_request(err.to_string()))?
                .to_vec();
            files.push(UploadedFile {
                name: filename,
                content_type,
                bytes,
            });
        } else if field_name == "name" {
            name = field
                .text()
                .await
                .map_err(|err| ApiError::bad_request(err.to_string()))?;
        } else {
            let _ = field.bytes().await;
        }
    }
    Ok(EnrollForm { name, files })
}

impl AsrHealthBody {
    fn from_upstream(reachable: bool, asr_server_url: String, upstream: Option<Value>) -> Self {
        let parsed = upstream.as_ref();
        Self {
            reachable,
            asr_ws_url: crate::asr_websocket_url(&asr_server_url),
            asr_server_url,
            loaded: parsed.and_then(|value| json_opt_bool(value, "loaded")),
            model: parsed.and_then(|value| json_opt_string(value, "model")),
            model_path: parsed.and_then(|value| json_opt_string(value, "model_path")),
            device: parsed.and_then(|value| json_opt_string(value, "device")),
            compute_type: parsed.and_then(|value| json_opt_string(value, "compute_type")),
            vram_mb: parsed.and_then(|value| json_opt_f64(value, "vram_mb")),
            cold_start_sec: parsed.and_then(|value| json_opt_f64(value, "cold_start_sec")),
            speaker_encoder: parsed.and_then(|value| json_opt_string(value, "speaker_encoder")),
            upstream,
        }
    }
}

#[derive(Serialize)]
struct AsrHealthBody {
    reachable: bool,
    asr_server_url: String,
    asr_ws_url: String,
    loaded: Option<bool>,
    model: Option<String>,
    model_path: Option<String>,
    device: Option<String>,
    compute_type: Option<String>,
    vram_mb: Option<f64>,
    cold_start_sec: Option<f64>,
    speaker_encoder: Option<String>,
    upstream: Option<Value>,
}

#[derive(Serialize)]
struct StreamUrlBody {
    asr_ws_url: String,
    asr_server_url: String,
}

#[derive(Debug, Deserialize)]
struct SwitchBody {
    model_path: String,
    #[serde(default)]
    model_name: Option<String>,
}

#[derive(Serialize)]
struct SwitchResponse {
    ok: bool,
    model: Option<String>,
    model_path: Option<String>,
    vram_mb: Option<f64>,
    upstream: Value,
}

#[derive(Serialize)]
struct SpeakerDiagnostics {
    kept: Option<i64>,
    rejected: Option<i64>,
    mean_similarity: Option<f64>,
}

#[derive(Serialize)]
struct TranscribeBody {
    transcript: String,
    glossary_used: String,
    hotwords_used: String,
    asr_model: Option<String>,
    speaker_diagnostics: Option<SpeakerDiagnostics>,
    saved_note: Option<NoteDetail>,
    upstream: Value,
}

#[derive(Debug, Deserialize)]
struct FeedbackBody {
    asr_raw: String,
    user_corrected: String,
    #[serde(default)]
    speaker_profile: Option<String>,
    #[serde(default)]
    domain: Option<String>,
    #[serde(default)]
    prompt_used: Option<String>,
    #[serde(default)]
    doc_id: Option<String>,
}

#[derive(Serialize)]
struct UpstreamFeedback {
    asr_raw: String,
    user_corrected: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_used: Option<String>,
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

    #[test]
    fn merges_glossary_and_user_hotwords_without_duplicates() {
        assert_eq!(
            merge_hotwords("MAPPO MEC", "mec sqlite-vec"),
            "MAPPO MEC sqlite-vec"
        );
        assert_eq!(merge_hotwords("", "  "), "");
        assert_eq!(merge_hotwords("CTranslate2", ""), "CTranslate2");
    }

    #[test]
    fn speaker_diagnostics_are_none_when_all_fields_missing() {
        assert!(speaker_diagnostics_from(&json!({"text": "hi"})).is_none());
        let parsed = speaker_diagnostics_from(&json!({
            "speaker_segments_kept": 12,
            "speaker_segments_rejected": 4,
            "speaker_mean_similarity": 0.81
        }))
        .expect("diagnostics");
        assert_eq!(parsed.kept, Some(12));
        assert_eq!(parsed.rejected, Some(4));
        assert_eq!(parsed.mean_similarity, Some(0.81));
    }

    #[test]
    fn glossary_postprocess_defaults_to_true() {
        assert!(glossary_postprocess_flag(None));
        assert!(glossary_postprocess_flag(Some("")));
        assert!(glossary_postprocess_flag(Some("true")));
        assert!(!glossary_postprocess_flag(Some("false")));
    }

    #[test]
    fn feedback_hotwords_payload_reads_terms_or_string() {
        assert_eq!(
            hotwords_from_feedback_payload(&json!({"terms": ["MAPPO", " MEC "]})),
            vec!["MAPPO".to_string(), "MEC".to_string()]
        );
        assert_eq!(
            hotwords_from_feedback_payload(&json!({"hotwords_string": "GRPO, sqlite-vec"})),
            vec!["GRPO".to_string(), "sqlite-vec".to_string()]
        );
    }
}
