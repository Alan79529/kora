//! REST API over the Kora vault, memory inbox, and knowledge graph.

use std::path::Path as FsPath;

use axum::body::Bytes;
use axum::extract::multipart::MultipartRejection;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Json, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::Router;
use kora_core::{
    CreateMemoryInput, DoctorOptions, DoctorReport, DomainGlossary, EmbeddingReindexReport,
    FindScope, FolderImportReport, GlossaryEntry, GraphNeighborhood, GraphRebuildReport,
    GraphSnapshot, InboxItem, IngestReport, KoraStatus, L0IngestConfig, L0IngestStatus,
    MemoryBriefing, MemoryHit, MemoryRecord, MemoryRelationEdge, NoteDetail, NoteInput, NoteRecord,
    ProposeMemoryInput, ReindexProgress, SearchHit, SearchMode, SearchQuery, SpaceSummary,
    UnifiedFindQuery, UnifiedFindResult, UpdateMemoryInput, WhisperCorrectionPair,
    WikilinkSuggestion,
};
use serde::{Deserialize, Serialize};

use crate::{
    blank_owned, blank_ref, block, read_multipart, write_upload, ApiError, AppState, SERVER_VERSION,
};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/api/doctor", get(doctor))
        .route("/v1/briefing", get(briefing))
        .route("/v1/spaces", get(spaces))
        .route("/v1/glossary", get(glossary))
        .route("/glossary", get(glossary))
        .route("/v1/notes", get(list_notes).post(create_note))
        .route("/v1/notes/import", post(import_note))
        .route("/v1/notes/import-folder", post(import_folder))
        .route("/v1/notes/clip-url", post(clip_url))
        .route("/v1/notes/suggest-links", post(suggest_links))
        .route(
            "/v1/notes/{id}",
            get(get_note).put(update_note).delete(delete_note),
        )
        .route(
            "/v1/notes/{id}/voice-feedback-sent",
            post(mark_voice_feedback_sent),
        )
        .route("/v1/search", get(search))
        .route("/v1/find", get(find))
        .route("/v1/memories", get(list_memories).post(create_memory))
        .route("/v1/memories/propose", post(propose_memory))
        .route("/v1/memories/recall", get(recall_memories))
        .route("/v1/memories/{id}/pin", post(pin_memory))
        .route("/v1/memories/{id}/supersede", post(supersede_memory))
        .route(
            "/v1/memories/{id}",
            put(update_memory).delete(delete_memory),
        )
        .route("/v1/inbox", get(list_inbox))
        .route("/v1/inbox/{id}/approve", post(approve_inbox))
        .route("/v1/inbox/{id}/reject", post(reject_inbox))
        .route("/v1/graph", get(graph))
        .route("/v1/graph/rebuild", post(rebuild_graph))
        .route("/v1/graph/neighbors", get(graph_neighbors))
        .route("/v1/embeddings/reindex", post(reindex_embeddings))
        .route("/v1/asr/config", get(get_asr_config).put(put_asr_config))
        .route("/v1/ingest/status", get(ingest_status))
        .route("/v1/ingest/sync", post(ingest_sync))
        .route("/v1/memories/{id}/relations", get(memory_relations))
        .route("/v1/dream/whisper-pairs", get(whisper_pairs))
}

#[allow(clippy::unused_async)]
pub(crate) async fn not_found() -> ApiError {
    ApiError::not_found("route not found")
}

async fn health(State(state): State<AppState>) -> Result<Json<HealthBody>, ApiError> {
    let asr_server_url = crate::live_asr_url(&state);
    let indexing = state.engine.reindex_progress();
    let status = block(move || state.engine.status()).await?;
    Ok(Json(HealthBody {
        status,
        asr_ws_url: crate::asr_websocket_url(&asr_server_url),
        asr_server_url,
        version: SERVER_VERSION,
        indexing,
    }))
}

async fn doctor(
    State(state): State<AppState>,
    query: Result<Query<DoctorQuery>, QueryRejection>,
) -> Result<Json<DoctorReport>, ApiError> {
    let query = query_params(query)?;
    let options = DoctorOptions {
        kora_home: Some(state.kora_home.clone()),
        kora_host: state.config.host.clone(),
        kora_port: state.config.port,
        asr_server_url: crate::live_asr_url(&state),
        self_check: query.self_check.unwrap_or(false),
        ..DoctorOptions::default()
    };
    let report = tokio::task::spawn_blocking(move || kora_core::run_doctor_with_options(&options))
        .await
        .map_err(|err| ApiError::internal(format!("doctor task failed: {err}")))??;
    Ok(Json(report))
}

async fn briefing(
    State(state): State<AppState>,
    query: Result<Query<BriefingQuery>, QueryRejection>,
) -> Result<Json<MemoryBriefing>, ApiError> {
    let query = query_params(query)?;
    let space = blank_owned(query.space);
    let budget = query.budget_tokens.unwrap_or(500) as usize;
    let briefing = block(move || state.engine.compile_briefing(budget, space.as_deref())).await?;
    Ok(Json(briefing))
}

async fn spaces(State(state): State<AppState>) -> Result<Json<Vec<SpaceSummary>>, ApiError> {
    Ok(Json(block(move || state.engine.list_spaces()).await?))
}

async fn glossary(
    State(state): State<AppState>,
    query: Result<Query<GlossaryQuery>, QueryRejection>,
) -> Result<Json<GlossaryBody>, ApiError> {
    let query = query_params(query)?;
    let space = blank_owned(query.space);
    let active_doc_id = blank_owned(query.active_doc_id);
    let budget = query.budget_tokens.unwrap_or(180) as usize;
    let glossary = block(move || {
        state.engine.export_glossary_for_context(
            space.as_deref(),
            active_doc_id.as_deref(),
            &[],
            budget,
        )
    })
    .await?;
    Ok(Json(GlossaryBody::from(glossary)))
}

async fn list_notes(
    State(state): State<AppState>,
    query: Result<Query<NoteListQuery>, QueryRejection>,
) -> Result<Json<Vec<NoteRecord>>, ApiError> {
    let query = query_params(query)?;
    let space = blank_owned(query.space);
    let limit = i64::from(query.limit.unwrap_or(100));
    let offset = i64::from(query.offset.unwrap_or(0));
    let notes = block(move || state.engine.list_notes(space.as_deref(), limit, offset)).await?;
    Ok(Json(notes))
}

async fn create_note(
    State(state): State<AppState>,
    body: Result<Json<NoteBody>, JsonRejection>,
) -> Result<(StatusCode, Json<NoteDetail>), ApiError> {
    let input = note_input(json_body(body)?);
    let detail = block(move || {
        let record = state.engine.create_note(&input)?;
        state.engine.get_note(&record.id)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

async fn get_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NoteDetail>, ApiError> {
    Ok(Json(block(move || state.engine.get_note(&id)).await?))
}

async fn update_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<NoteBody>, JsonRejection>,
) -> Result<Json<NoteDetail>, ApiError> {
    let input = note_input(json_body(body)?);
    let detail = block(move || {
        let record = state.engine.update_note(&id, &input)?;
        state.engine.get_note(&record.id)
    })
    .await?;
    Ok(Json(detail))
}

async fn delete_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeletedBody>, ApiError> {
    let target = id.clone();
    block(move || state.engine.delete_note(&target)).await?;
    Ok(Json(DeletedBody { deleted: true, id }))
}

async fn import_note(
    State(state): State<AppState>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<(StatusCode, Json<NoteDetail>), ApiError> {
    let multipart = multipart.map_err(|err| ApiError::bad_request(err.to_string()))?;
    let form = read_multipart(multipart, "upload.bin").await?;
    let file = form
        .file
        .ok_or_else(|| ApiError::bad_request("multipart field file is required"))?;
    let space = blank_ref(form.fields.get("space").map(String::as_str))
        .unwrap_or("general")
        .to_string();
    let title = blank_ref(form.fields.get("title").map(String::as_str)).map(str::to_string);
    let (upload, path) = write_upload(&file.name, &file.bytes)?;
    let detail = block(move || {
        let _upload = upload;
        let record = state.engine.ingest_file(&path, &space, title.as_deref())?;
        state.engine.get_note(&record.id)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(detail)))
}

async fn clip_url(
    State(state): State<AppState>,
    body: Result<Json<ClipUrlBody>, JsonRejection>,
) -> Result<(StatusCode, Json<ClipUrlResponse>), ApiError> {
    let body = json_body(body)?;
    let url = crate::clipper::validate_http_url(&body.url).map_err(ApiError::bad_request)?;
    crate::clipper::assert_public_clip_url(&url, state.config.allow_loopback_clips)
        .map_err(ApiError::bad_request)?;
    let html = crate::clipper::fetch_html(&state.external_http, &url).await?;
    let date = crate::clipper::today_utc();
    let parse_url = url.clone();
    let clipped =
        tokio::task::spawn_blocking(move || crate::clipper::html_to_note(&html, &parse_url, &date))
            .await
            .map_err(|err| ApiError::internal(format!("clip parse failed: {err}")))?;
    let title = blank_owned(body.title).unwrap_or(clipped.title);
    let space = blank_owned(body.space).unwrap_or_else(|| "general".to_string());
    let mut tags = vec!["web-clip".to_string()];
    for tag in body.tags {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        if !tags.iter().any(|existing| existing == tag) {
            tags.push(tag.to_string());
        }
    }
    let input = NoteInput {
        title: title.clone(),
        body: clipped.markdown,
        space,
        tags,
        source: url.clone(),
    };
    let note = block(move || {
        let record = state.engine.create_note(&input)?;
        state.engine.get_note(&record.id)
    })
    .await?;
    let char_count = usize::try_from(note.meta.char_count.max(0)).unwrap_or(0);
    Ok((
        StatusCode::CREATED,
        Json(ClipUrlResponse {
            note,
            url,
            title,
            char_count,
        }),
    ))
}

async fn reindex_embeddings(
    State(state): State<AppState>,
) -> Result<Json<EmbeddingReindexReport>, ApiError> {
    Ok(Json(
        block(move || state.engine.reindex_embeddings()).await?,
    ))
}

async fn import_folder(
    State(state): State<AppState>,
    body: Result<Json<ImportFolderBody>, JsonRejection>,
) -> Result<Json<FolderImportReport>, ApiError> {
    let body = json_body(body)?;
    let path = body.path.trim().to_string();
    if path.is_empty() {
        return Err(ApiError::bad_request("path is required"));
    }
    let space = blank_owned(body.space);
    let max_files = body.max_files.unwrap_or(0) as usize;
    let engine = std::sync::Arc::clone(&state.engine);
    let report = block({
        let engine = std::sync::Arc::clone(&engine);
        move || engine.import_folder(FsPath::new(&path), space.as_deref(), max_files)
    })
    .await?;
    engine.spawn_background_reindex();
    Ok(Json(report))
}

async fn suggest_links(
    State(state): State<AppState>,
    body: Result<Json<SuggestLinksBody>, JsonRejection>,
) -> Result<Json<SuggestLinksResponse>, ApiError> {
    let body = json_body(body)?;
    if body.body.trim().is_empty() {
        return Err(ApiError::bad_request("body is required"));
    }
    let doc_id = blank_owned(body.doc_id);
    let limit = body.limit.unwrap_or(0);
    let suggestions = block(move || {
        state
            .engine
            .suggest_wikilinks(doc_id.as_deref(), &body.body, limit)
    })
    .await?;
    Ok(Json(SuggestLinksResponse { suggestions }))
}

async fn mark_voice_feedback_sent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<VoiceFeedbackBody>, ApiError> {
    let target = id.clone();
    block(move || state.engine.mark_voice_feedback_sent(&target)).await?;
    Ok(Json(VoiceFeedbackBody {
        feedback_sent: true,
        id,
    }))
}

async fn find(
    State(state): State<AppState>,
    query: Result<Query<FindParams>, QueryRejection>,
) -> Result<Json<UnifiedFindResult>, ApiError> {
    let query = query_params(query)?;
    let scope = parse_find_scope(query.scope.as_deref())?;
    let request = UnifiedFindQuery {
        query: blank_owned(query.q),
        scope,
        space: blank_owned(query.space),
        related_to: blank_owned(query.related_to),
        limit: query.limit.unwrap_or(8) as usize,
    };
    Ok(Json(
        block(move || state.engine.unified_find(&request)).await?,
    ))
}

async fn search(
    State(state): State<AppState>,
    query: Result<Query<SearchParams>, QueryRejection>,
) -> Result<Json<SearchBody>, ApiError> {
    let query = query_params(query)?;
    let mode = parse_mode(query.mode.as_deref())?;
    let mut request = SearchQuery::new(query.q.clone());
    request.space = blank_owned(query.space);
    request.mode = mode;
    request.limit = query.limit.unwrap_or(20) as usize;
    request.dedup_by_doc = true;
    let hits = block(move || state.engine.search(&request)).await?;
    Ok(Json(SearchBody {
        query: query.q,
        mode,
        hits,
    }))
}

async fn list_memories(
    State(state): State<AppState>,
    query: Result<Query<MemoryListQuery>, QueryRejection>,
) -> Result<Json<Vec<MemoryRecord>>, ApiError> {
    let query = query_params(query)?;
    let status = blank_owned(query.status);
    let space = blank_owned(query.space);
    let include_superseded = query.include_superseded.unwrap_or(false);
    let limit = query.limit.unwrap_or(100) as usize;
    let memories = block(move || {
        state.engine.list_memories(
            status.as_deref(),
            space.as_deref(),
            include_superseded,
            limit,
        )
    })
    .await?;
    Ok(Json(memories))
}

async fn create_memory(
    State(state): State<AppState>,
    body: Result<Json<CreateMemoryBody>, JsonRejection>,
) -> Result<(StatusCode, Json<MemoryRecord>), ApiError> {
    let input = create_input(json_body(body)?);
    let record = block(move || state.engine.create_memory(&input)).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn propose_memory(
    State(state): State<AppState>,
    body: Result<Json<CreateMemoryBody>, JsonRejection>,
) -> Result<(StatusCode, Json<MemoryRecord>), ApiError> {
    let input = propose_input(json_body(body)?);
    let record = block(move || state.engine.propose_memory(&input)).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn recall_memories(
    State(state): State<AppState>,
    query: Result<Query<RecallQuery>, QueryRejection>,
) -> Result<Json<Vec<MemoryHit>>, ApiError> {
    let query = query_params(query)?;
    let space = blank_owned(query.space);
    let include_superseded = query.include_superseded.unwrap_or(false);
    let limit = query.limit.unwrap_or(10) as usize;
    let q = query.q;
    let hits = block(move || {
        state
            .engine
            .recall_memories(&q, space.as_deref(), include_superseded, limit)
    })
    .await?;
    Ok(Json(hits))
}

async fn pin_memory(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<PinBody>, JsonRejection>,
) -> Result<Json<MemoryRecord>, ApiError> {
    let pinned = json_body(body)?.pinned;
    Ok(Json(
        block(move || state.engine.set_pin(&id, pinned)).await?,
    ))
}

async fn supersede_memory(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<CreateMemoryBody>, JsonRejection>,
) -> Result<Json<MemoryRecord>, ApiError> {
    let input = create_input(json_body(body)?);
    let record = block(move || state.engine.supersede_memory(&id, &input)).await?;
    Ok(Json(record))
}

async fn update_memory(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<UpdateMemoryInput>, JsonRejection>,
) -> Result<Json<MemoryRecord>, ApiError> {
    let input = json_body(body)?;
    Ok(Json(
        block(move || state.engine.update_memory(&id, &input)).await?,
    ))
}

async fn delete_memory(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeletedBody>, ApiError> {
    let target = id.clone();
    block(move || state.engine.delete_memory(&target)).await?;
    Ok(Json(DeletedBody { deleted: true, id }))
}

async fn list_inbox(
    State(state): State<AppState>,
    query: Result<Query<SpaceQuery>, QueryRejection>,
) -> Result<Json<Vec<InboxItem>>, ApiError> {
    let space = blank_owned(query_params(query)?.space);
    Ok(Json(
        block(move || state.engine.list_inbox(space.as_deref())).await?,
    ))
}

async fn approve_inbox(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Result<Json<ApproveBody>, JsonRejection>,
) -> Result<Json<MemoryRecord>, ApiError> {
    let body = json_body(body)?;
    let text = present_text(body.text);
    let space = blank_owned(body.space);
    let kind = blank_owned(body.kind);
    let supersedes_id = blank_owned(body.supersedes_id);
    let pinned = body.pinned;
    let record = block(move || {
        state.engine.approve_inbox_item(
            &id,
            text.as_deref(),
            space.as_deref(),
            kind.as_deref(),
            pinned,
            supersedes_id.as_deref(),
        )
    })
    .await?;
    Ok(Json(record))
}

async fn reject_inbox(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RejectedBody>, ApiError> {
    let target = id.clone();
    block(move || state.engine.reject_inbox_item(&target)).await?;
    Ok(Json(RejectedBody { rejected: true, id }))
}

async fn graph(
    State(state): State<AppState>,
    query: Result<Query<GraphQuery>, QueryRejection>,
) -> Result<Json<GraphSnapshot>, ApiError> {
    let query = query_params(query)?;
    let space = blank_owned(query.space);
    let max_nodes = query.max_nodes.unwrap_or(120) as usize;
    let include_notes = query.include_notes.unwrap_or(false);
    let min_mentions = query.min_mentions.unwrap_or(1);
    let kinds = parse_kinds(query.kinds);
    let snapshot = block(move || {
        state.engine.graph_snapshot_with_options(
            space.as_deref(),
            max_nodes,
            include_notes,
            min_mentions,
            kinds.as_deref(),
        )
    })
    .await?;
    Ok(Json(snapshot))
}

async fn rebuild_graph(
    State(state): State<AppState>,
) -> Result<Json<GraphRebuildReport>, ApiError> {
    Ok(Json(block(move || state.engine.rebuild_graph()).await?))
}

#[allow(clippy::unused_async)]
async fn get_asr_config(State(state): State<AppState>) -> Json<AsrConfigBody> {
    Json(asr_config_body(&crate::live_asr_url(&state)))
}

async fn put_asr_config(
    State(state): State<AppState>,
    body: Result<Json<AsrConfigUpdate>, JsonRejection>,
) -> Result<Json<AsrConfigBody>, ApiError> {
    let url = crate::normalize_asr_url(&json_body(body)?.asr_server_url)?;
    crate::persist_asr_url(&state.kora_home, &url)?;
    state.asr_url.set(url.clone());
    Ok(Json(asr_config_body(&url)))
}

async fn ingest_status(State(state): State<AppState>) -> Result<Json<IngestStatusBody>, ApiError> {
    let body = block(move || {
        let status = state.engine.l0_ingest_status()?;
        let kora = state.engine.status()?;
        Ok(IngestStatusBody {
            gate_active: kora.gate_model.is_some(),
            gate_model: kora.gate_model,
            status,
        })
    })
    .await?;
    Ok(Json(body))
}

async fn ingest_sync(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<IngestReport>, ApiError> {
    let config = parse_ingest_config(&body)?;
    Ok(Json(
        block(move || state.engine.ingest_l0(&config)).await?,
    ))
}

async fn memory_relations(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<EnrichedMemoryRelation>>, ApiError> {
    let memory_id = id;
    let relations = block(move || {
        let edges = state.engine.list_memory_relations(&memory_id, None)?;
        let memories = state
            .engine
            .list_memories(None, None, true, usize::MAX)?;
        let mut out = Vec::with_capacity(edges.len());
        for edge in edges {
            let peer_id = if edge.src_id == memory_id {
                edge.dst_id.clone()
            } else {
                edge.src_id.clone()
            };
            let peer_text = memories
                .iter()
                .find(|memory| memory.id == peer_id)
                .map(|memory| memory.text.clone());
            let (peer_id, peer_text) = match peer_text {
                Some(text) => (Some(peer_id), Some(text)),
                None => (None, None),
            };
            out.push(EnrichedMemoryRelation {
                edge,
                peer_id,
                peer_text,
            });
        }
        Ok(out)
    })
    .await?;
    Ok(Json(relations))
}

async fn whisper_pairs(
    State(state): State<AppState>,
    query: Result<Query<WhisperPairsQuery>, QueryRejection>,
) -> Result<Json<WhisperPairsBody>, ApiError> {
    let query = query_params(query)?;
    let limit = query.limit.unwrap_or(200).clamp(1, 2000) as usize;
    let pairs = block(move || state.engine.export_whisper_correction_pairs(limit)).await?;
    Ok(Json(WhisperPairsBody {
        count: pairs.len(),
        pairs,
    }))
}

fn parse_ingest_config(body: &[u8]) -> Result<L0IngestConfig, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(L0IngestConfig::discover_default());
    }
    let value: serde_json::Value = serde_json::from_slice(body)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    if value.is_null() {
        return Ok(L0IngestConfig::discover_default());
    }
    let config: L0IngestConfig = serde_json::from_value(value)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    if config == L0IngestConfig::default() {
        Ok(L0IngestConfig::discover_default())
    } else {
        Ok(config)
    }
}

async fn graph_neighbors(
    State(state): State<AppState>,
    query: Result<Query<NeighborQuery>, QueryRejection>,
) -> Result<Json<GraphNeighborhood>, ApiError> {
    let query = query_params(query)?;
    if query.entity.trim().is_empty() {
        return Err(ApiError::bad_request("entity is required"));
    }
    let hops = query.hops.unwrap_or(1) as usize;
    let limit = query.limit.unwrap_or(30) as usize;
    let neighborhood =
        block(move || state.engine.graph_neighbors(&query.entity, hops, limit)).await?;
    Ok(Json(neighborhood))
}

fn note_input(body: NoteBody) -> NoteInput {
    NoteInput {
        title: body.title,
        body: body.body,
        space: body.space,
        tags: body.tags,
        source: body.source,
    }
}

fn create_input(body: CreateMemoryBody) -> CreateMemoryInput {
    CreateMemoryInput {
        text: body.text,
        kind: blank_owned(body.kind),
        space: blank_owned(body.space),
        importance: body.importance,
        source_agent: blank_owned(body.source_agent),
        source_doc_ids: body.source_doc_ids,
        supersedes_hint: blank_owned(body.supersedes_hint),
        pinned: body.pinned,
    }
}

fn propose_input(body: CreateMemoryBody) -> ProposeMemoryInput {
    ProposeMemoryInput {
        text: body.text,
        kind: blank_owned(body.kind),
        space: blank_owned(body.space),
        importance: body.importance,
        source_agent: blank_owned(body.source_agent),
        source_doc_ids: body.source_doc_ids,
        supersedes_hint: blank_owned(body.supersedes_hint),
    }
}

fn present_text(value: Option<String>) -> Option<String> {
    value.filter(|item| !item.trim().is_empty())
}

fn parse_kinds(raw: Option<String>) -> Option<Vec<String>> {
    let kinds: Vec<String> = raw?
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if kinds.is_empty() {
        None
    } else {
        Some(kinds)
    }
}

fn asr_config_body(asr_server_url: &str) -> AsrConfigBody {
    AsrConfigBody {
        asr_server_url: asr_server_url.to_string(),
        asr_ws_url: crate::asr_websocket_url(asr_server_url),
    }
}

fn parse_find_scope(scope: Option<&str>) -> Result<FindScope, ApiError> {
    match blank_ref(scope)
        .unwrap_or("all")
        .to_ascii_lowercase()
        .as_str()
    {
        "all" => Ok(FindScope::All),
        "notes" => Ok(FindScope::Notes),
        "memories" => Ok(FindScope::Memories),
        other => Err(ApiError::bad_request(format!(
            "unknown find scope: {other}"
        ))),
    }
}

fn parse_mode(mode: Option<&str>) -> Result<SearchMode, ApiError> {
    match blank_ref(mode)
        .unwrap_or("hybrid")
        .to_ascii_lowercase()
        .as_str()
    {
        "hybrid" => Ok(SearchMode::Hybrid),
        "bm25" => Ok(SearchMode::Bm25),
        "vector" => Ok(SearchMode::Vector),
        other => Err(ApiError::bad_request(format!(
            "unknown search mode: {other}"
        ))),
    }
}

fn json_body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    body.map(|Json(value)| value)
        .map_err(|err| ApiError::bad_request(err.to_string()))
}

fn query_params<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    query
        .map(|Query(value)| value)
        .map_err(|err| ApiError::bad_request(err.to_string()))
}

#[derive(Serialize)]
struct HealthBody {
    #[serde(flatten)]
    status: KoraStatus,
    asr_server_url: String,
    asr_ws_url: String,
    version: &'static str,
    indexing: ReindexProgress,
}

#[derive(Serialize)]
struct GlossaryBody {
    terms: Vec<String>,
    entries: Vec<GlossaryEntry>,
    prompt: String,
    hotwords: String,
    token_estimate: usize,
}

impl From<DomainGlossary> for GlossaryBody {
    fn from(glossary: DomainGlossary) -> Self {
        let terms = glossary
            .terms
            .iter()
            .map(|entry| entry.term.clone())
            .collect();
        Self {
            terms,
            entries: glossary.terms,
            prompt: glossary.prompt,
            hotwords: glossary.hotwords,
            token_estimate: glossary.token_estimate,
        }
    }
}

#[derive(Serialize)]
struct SearchBody {
    query: String,
    mode: SearchMode,
    hits: Vec<SearchHit>,
}

#[derive(Serialize)]
struct DeletedBody {
    deleted: bool,
    id: String,
}

#[derive(Serialize)]
struct RejectedBody {
    rejected: bool,
    id: String,
}

#[derive(Debug, Deserialize)]
struct DoctorQuery {
    #[serde(default)]
    self_check: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct BriefingQuery {
    #[serde(default)]
    budget_tokens: Option<u32>,
    #[serde(default)]
    space: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GlossaryQuery {
    #[serde(default)]
    budget_tokens: Option<u32>,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    active_doc_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SuggestLinksBody {
    #[serde(default)]
    doc_id: Option<String>,
    body: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Serialize)]
struct SuggestLinksResponse {
    suggestions: Vec<WikilinkSuggestion>,
}

#[derive(Serialize)]
struct VoiceFeedbackBody {
    feedback_sent: bool,
    id: String,
}

#[derive(Debug, Deserialize)]
struct FindParams {
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    related_to: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct NoteListQuery {
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
    #[serde(default)]
    offset: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ImportFolderBody {
    path: String,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    max_files: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ClipUrlBody {
    url: String,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Serialize)]
struct ClipUrlResponse {
    note: NoteDetail,
    url: String,
    title: String,
    char_count: usize,
}

#[derive(Debug, Deserialize)]
struct NoteBody {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    space: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    source: String,
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    q: String,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct MemoryListQuery {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    include_superseded: Option<bool>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RecallQuery {
    q: String,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    include_superseded: Option<bool>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct SpaceQuery {
    #[serde(default)]
    space: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GraphQuery {
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    max_nodes: Option<u32>,
    #[serde(default)]
    include_notes: Option<bool>,
    #[serde(default)]
    min_mentions: Option<i64>,
    #[serde(default)]
    kinds: Option<String>,
}

#[derive(Serialize)]
struct AsrConfigBody {
    asr_server_url: String,
    asr_ws_url: String,
}

#[derive(Debug, Deserialize)]
struct AsrConfigUpdate {
    asr_server_url: String,
}

#[derive(Debug, Deserialize)]
struct NeighborQuery {
    entity: String,
    #[serde(default)]
    hops: Option<u32>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct CreateMemoryBody {
    text: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    importance: Option<f64>,
    #[serde(default)]
    source_agent: Option<String>,
    #[serde(default)]
    source_doc_ids: Vec<String>,
    #[serde(default)]
    supersedes_hint: Option<String>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Debug, Deserialize)]
struct PinBody {
    pinned: bool,
}

#[derive(Debug, Deserialize, Default)]
struct ApproveBody {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    space: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    pinned: Option<bool>,
    #[serde(default)]
    supersedes_id: Option<String>,
}

#[derive(Serialize)]
struct IngestStatusBody {
    #[serde(flatten)]
    status: L0IngestStatus,
    gate_active: bool,
    gate_model: Option<String>,
}

#[derive(Serialize)]
struct EnrichedMemoryRelation {
    #[serde(flatten)]
    edge: MemoryRelationEdge,
    peer_id: Option<String>,
    peer_text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WhisperPairsQuery {
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Serialize)]
struct WhisperPairsBody {
    count: usize,
    pairs: Vec<WhisperCorrectionPair>,
}
