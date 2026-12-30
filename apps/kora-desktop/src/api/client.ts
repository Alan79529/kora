/// <reference types="vite/client" />

import type {
  ApproveInboxBody,
  AsrConfigResponse,
  AsrFeedbackBody,
  AsrFeedbackResponse,
  AsrHealth,
  AsrSwitchResponse,
  ClipUrlInput,
  ClipUrlResponse,
  CreateMemoryBody,
  DeletedBody,
  DoctorReport,
  EmbeddingReindexReport,
  FindScope,
  FolderImportReport,
  GlossaryResponse,
  GraphNeighborhood,
  GraphQuery,
  GraphRebuildReport,
  GraphSnapshot,
  HealthResponse,
  ImportFolderRequest,
  ImportNoteInput,
  InboxItem,
  IngestStatusResponse,
  IngestSyncReport,
  MemoryBriefing,
  MemoryHit,
  MemoryRecord,
  MemoryRelationItem,
  NoteBody,
  NoteDetail,
  NoteRecord,
  RejectedBody,
  SearchMode,
  SearchResponse,
  SpaceSummary,
  SpeakerProfileInfo,
  TranscribeInput,
  TranscribeResponse,
  UnifiedFindResult,
  UpdateMemoryBody,
  WhisperPairsResponse,
  WikilinkSuggestion,
} from "./types";

const DEFAULT_API_BASE = "http://127.0.0.1:7788";

export class KoraApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "KoraApiError";
    this.status = status;
    this.code = code;
  }
}

export function defaultApiBaseUrl(): string {
  const configured = import.meta.env.VITE_KORA_API_URL;
  if (typeof configured === "string" && configured.trim()) {
    return configured.trim().replace(/\/$/, "");
  }
  return DEFAULT_API_BASE;
}

export async function resolveApiBaseUrl(): Promise<string> {
  const fallback = defaultApiBaseUrl();
  try {
    if (typeof window === "undefined" || !hasTauriInternals()) {
      return fallback;
    }
    const { invoke } = await import("@tauri-apps/api/core");
    const url = await invoke<string>("get_api_base_url");
    if (typeof url === "string" && url.trim()) {
      return url.trim().replace(/\/$/, "");
    }
    return fallback;
  } catch {
    return fallback;
  }
}

function hasTauriInternals(): boolean {
  const host = window as Window & { __TAURI_INTERNALS__?: unknown };
  return Boolean(host.__TAURI_INTERNALS__);
}

export function errorMessage(error: unknown): string {
  if (error instanceof KoraApiError) {
    if (error.message.trim()) return error.message;
  }
  if (error instanceof Error && error.message.trim()) return error.message;
  return "Something went wrong";
}

export async function copyToClipboard(value: string): Promise<void> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(value);
      return;
    }
  } catch {
    // Fall through to the textarea path when the async clipboard API rejects.
  }
  const area = document.createElement("textarea");
  area.value = value;
  area.setAttribute("readonly", "true");
  area.style.position = "fixed";
  area.style.left = "-9999px";
  document.body.appendChild(area);
  area.select();
  const copied = document.execCommand("copy");
  area.remove();
  if (!copied) {
    throw new Error("Could not copy to the clipboard");
  }
}

type QueryValue = string | number | boolean | undefined;

function toQuery(params: Record<string, QueryValue>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === "") continue;
    search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : "";
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function appendField(form: FormData, key: string, value: string | undefined) {
  if (!value || !value.trim()) return;
  form.append(key, value.trim());
}

export class KoraClient {
  constructor(private readonly baseUrl: string) {}

  getHealth(): Promise<HealthResponse> {
    return this.request("/health");
  }

  getDoctor(query: { self_check?: boolean } = {}): Promise<DoctorReport> {
    return this.request(`/api/doctor${toQuery(query)}`);
  }

  getBriefing(query: { budget_tokens?: number; space?: string } = {}): Promise<MemoryBriefing> {
    return this.request(`/v1/briefing${toQuery(query)}`);
  }

  listSpaces(): Promise<SpaceSummary[]> {
    return this.request("/v1/spaces");
  }

  getGlossary(
    query: { space?: string; active_doc_id?: string; budget_tokens?: number } = {},
  ): Promise<GlossaryResponse> {
    return this.request(`/v1/glossary${toQuery(query)}`);
  }

  listNotes(query: { space?: string; limit?: number; offset?: number } = {}): Promise<NoteRecord[]> {
    return this.request(`/v1/notes${toQuery(query)}`);
  }

  getNote(id: string): Promise<NoteDetail> {
    return this.request(`/v1/notes/${encodeURIComponent(id)}`);
  }

  createNote(body: NoteBody): Promise<NoteDetail> {
    return this.request("/v1/notes", { method: "POST", body: JSON.stringify(body) });
  }

  updateNote(id: string, body: NoteBody): Promise<NoteDetail> {
    return this.request(`/v1/notes/${encodeURIComponent(id)}`, {
      method: "PUT",
      body: JSON.stringify(body),
    });
  }

  deleteNote(id: string): Promise<DeletedBody> {
    return this.request(`/v1/notes/${encodeURIComponent(id)}`, { method: "DELETE" });
  }

  suggestLinks(body: { doc_id?: string; body: string; limit?: number }): Promise<WikilinkSuggestion[]> {
    return this.request<{ suggestions: WikilinkSuggestion[] }>("/v1/notes/suggest-links", {
      method: "POST",
      body: JSON.stringify(body),
    }).then((res) => res.suggestions ?? []);
  }

  markVoiceFeedbackSent(docId: string): Promise<{ feedback_sent: boolean; id: string }> {
    return this.request(`/v1/notes/${encodeURIComponent(docId)}/voice-feedback-sent`, {
      method: "POST",
    });
  }

  importNoteFile(input: ImportNoteInput): Promise<NoteDetail> {
    const form = new FormData();
    form.append("file", input.file, input.file.name);
    appendField(form, "space", input.space);
    appendField(form, "title", input.title);
    return this.request("/v1/notes/import", { method: "POST", body: form });
  }

  importFolder(req: ImportFolderRequest): Promise<FolderImportReport> {
    const body: ImportFolderRequest = { path: req.path.trim() };
    if (req.space?.trim()) body.space = req.space.trim();
    if (req.max_files !== undefined) body.max_files = req.max_files;
    return this.request("/v1/notes/import-folder", {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  clipUrl(input: ClipUrlInput): Promise<ClipUrlResponse> {
    const body: ClipUrlInput = { url: input.url.trim() };
    if (input.space?.trim()) body.space = input.space.trim();
    if (input.title?.trim()) body.title = input.title.trim();
    const tags = (input.tags ?? []).map((tag) => tag.trim()).filter(Boolean);
    if (tags.length > 0) body.tags = tags;
    return this.request("/v1/notes/clip-url", {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  reindexEmbeddings(): Promise<EmbeddingReindexReport> {
    return this.request("/v1/embeddings/reindex", { method: "POST" });
  }

  find(query: {
    q?: string;
    scope?: FindScope;
    space?: string;
    related_to?: string;
    limit?: number;
  }): Promise<UnifiedFindResult> {
    return this.request(
      `/v1/find${toQuery({
        q: query.q,
        scope: query.scope ?? "all",
        space: query.space,
        related_to: query.related_to,
        limit: query.limit,
      })}`,
    );
  }

  search(query: {
    q: string;
    space?: string;
    mode?: SearchMode;
    limit?: number;
  }): Promise<SearchResponse> {
    return this.request(
      `/v1/search${toQuery({
        q: query.q,
        space: query.space,
        mode: query.mode ?? "hybrid",
        limit: query.limit,
      })}`,
    );
  }

  listMemories(
    query: {
      status?: string;
      space?: string;
      includeSuperseded?: boolean;
      limit?: number;
    } = {},
  ): Promise<MemoryRecord[]> {
    return this.request(
      `/v1/memories${toQuery({
        status: query.status,
        space: query.space,
        include_superseded: query.includeSuperseded ? true : undefined,
        limit: query.limit,
      })}`,
    );
  }

  createMemory(body: CreateMemoryBody): Promise<MemoryRecord> {
    return this.request("/v1/memories", { method: "POST", body: JSON.stringify(body) });
  }

  updateMemory(id: string, body: UpdateMemoryBody): Promise<MemoryRecord> {
    return this.request(`/v1/memories/${encodeURIComponent(id)}`, {
      method: "PUT",
      body: JSON.stringify(body),
    });
  }

  proposeMemory(body: CreateMemoryBody): Promise<MemoryRecord> {
    return this.request("/v1/memories/propose", { method: "POST", body: JSON.stringify(body) });
  }

  recallMemory(query: {
    q: string;
    space?: string;
    includeSuperseded?: boolean;
    limit?: number;
  }): Promise<MemoryHit[]> {
    return this.request(
      `/v1/memories/recall${toQuery({
        q: query.q,
        space: query.space,
        include_superseded: query.includeSuperseded ? true : undefined,
        limit: query.limit,
      })}`,
    );
  }

  setPin(id: string, pinned: boolean): Promise<MemoryRecord> {
    return this.request(`/v1/memories/${encodeURIComponent(id)}/pin`, {
      method: "POST",
      body: JSON.stringify({ pinned }),
    });
  }

  supersedeMemory(id: string, body: CreateMemoryBody): Promise<MemoryRecord> {
    return this.request(`/v1/memories/${encodeURIComponent(id)}/supersede`, {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  deleteMemory(id: string): Promise<DeletedBody> {
    return this.request(`/v1/memories/${encodeURIComponent(id)}`, { method: "DELETE" });
  }

  listMemoryRelations(id: string): Promise<MemoryRelationItem[]> {
    return this.request(`/v1/memories/${encodeURIComponent(id)}/relations`);
  }

  getIngestStatus(): Promise<IngestStatusResponse> {
    return this.request("/v1/ingest/status");
  }

  syncLocalIngest(): Promise<IngestSyncReport> {
    return this.request("/v1/ingest/sync", { method: "POST" });
  }

  exportWhisperPairs(limit = 500): Promise<WhisperPairsResponse> {
    return this.request(`/v1/dream/whisper-pairs${toQuery({ limit })}`);
  }

  listInbox(space?: string): Promise<InboxItem[]> {
    return this.request(`/v1/inbox${toQuery({ space })}`);
  }

  approveInbox(id: string, body: ApproveInboxBody): Promise<MemoryRecord> {
    return this.request(`/v1/inbox/${encodeURIComponent(id)}/approve`, {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  rejectInbox(id: string): Promise<RejectedBody> {
    return this.request(`/v1/inbox/${encodeURIComponent(id)}/reject`, { method: "POST" });
  }

  getGraph(query: GraphQuery = {}): Promise<GraphSnapshot> {
    return this.request(
      `/v1/graph${toQuery({
        space: query.space,
        max_nodes: query.max_nodes,
        include_notes: query.include_notes,
        min_mentions: query.min_mentions,
        kinds: query.kinds?.join(","),
      })}`,
    );
  }

  getAsrConfig(): Promise<AsrConfigResponse> {
    return this.request("/v1/asr/config");
  }

  updateAsrConfig(asr_server_url: string): Promise<AsrConfigResponse> {
    return this.request("/v1/asr/config", {
      method: "PUT",
      body: JSON.stringify({ asr_server_url }),
    });
  }

  rebuildGraph(): Promise<GraphRebuildReport> {
    return this.request("/v1/graph/rebuild", { method: "POST" });
  }

  getGraphNeighbors(query: {
    entity: string;
    hops?: number;
    limit?: number;
  }): Promise<GraphNeighborhood> {
    return this.request(`/v1/graph/neighbors${toQuery(query)}`);
  }

  getAsrHealth(): Promise<AsrHealth> {
    return this.request("/v1/asr/health");
  }

  switchAsrModel(body: { model_path: string; model_name?: string }): Promise<AsrSwitchResponse> {
    return this.request("/v1/asr/switch", {
      method: "POST",
      body: JSON.stringify(body),
    });
  }

  async listSpeakers(): Promise<SpeakerProfileInfo[]> {
    const res = await this.request<{ data?: SpeakerProfileInfo[] } | SpeakerProfileInfo[]>(
      "/v1/asr/speakers",
    );
    if (Array.isArray(res)) return res;
    return Array.isArray(res?.data) ? res.data : [];
  }

  enrollSpeaker(name: string, file: Blob, filename = "enroll.wav"): Promise<SpeakerProfileInfo> {
    const form = new FormData();
    form.append("name", name.trim());
    form.append("file", file, filename);
    return this.request("/v1/asr/speakers/enroll", { method: "POST", body: form });
  }

  deleteSpeaker(name: string): Promise<{ deleted?: boolean; name: string }> {
    return this.request(`/v1/asr/speakers/${encodeURIComponent(name)}`, { method: "DELETE" });
  }

  transcribeAudio(input: TranscribeInput): Promise<TranscribeResponse> {
    const form = new FormData();
    form.append("file", input.file, input.filename);
    appendField(form, "space", input.space);
    appendField(form, "active_doc_id", input.active_doc_id);
    appendField(form, "speaker_profile", input.speaker_profile);
    appendField(form, "denoise", input.denoise);
    appendField(form, "language", input.language);
    appendField(form, "prompt", input.prompt);
    appendField(form, "hotwords", input.hotwords);
    appendField(form, "title", input.title);
    if (input.glossary_postprocess !== undefined) {
      form.append("glossary_postprocess", input.glossary_postprocess ? "true" : "false");
    }
    if (input.save_as_note !== undefined) {
      form.append("save_as_note", input.save_as_note ? "true" : "false");
    }
    return this.request("/v1/asr/transcribe", { method: "POST", body: form });
  }

  submitAsrFeedback(body: AsrFeedbackBody): Promise<AsrFeedbackResponse> {
    const payload: AsrFeedbackBody = {
      asr_raw: body.asr_raw,
      user_corrected: body.user_corrected,
    };
    if (body.speaker_profile?.trim()) payload.speaker_profile = body.speaker_profile.trim();
    if (body.domain?.trim()) payload.domain = body.domain.trim();
    if (body.prompt_used?.trim()) payload.prompt_used = body.prompt_used.trim();
    if (body.doc_id?.trim()) payload.doc_id = body.doc_id.trim();
    return this.request("/v1/asr/feedback", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  private async request<T>(path: string, init: RequestInit = {}): Promise<T> {
    const headers = new Headers(init.headers);
    if (init.body !== undefined && !(init.body instanceof FormData) && !headers.has("Content-Type")) {
      headers.set("Content-Type", "application/json");
    }
    let response: Response;
    try {
      response = await fetch(this.endpoint(path), { ...init, headers });
    } catch (error) {
      const message = error instanceof Error ? error.message : "Network request failed";
      throw new KoraApiError(0, "network", message);
    }
    const text = await response.text();
    let payload: unknown = null;
    if (text) {
      try {
        payload = JSON.parse(text) as unknown;
      } catch {
        payload = null;
      }
    }
    if (!response.ok) {
      const record = isRecord(payload) ? payload : {};
      const message =
        typeof record.error === "string" ? record.error : response.statusText || "Request failed";
      const code = typeof record.code === "string" ? record.code : "http_error";
      throw new KoraApiError(response.status, code, message);
    }
    return payload as T;
  }

  private endpoint(path: string): string {
    const base = this.baseUrl.replace(/\/$/, "");
    return `${base}${path.startsWith("/") ? path : `/${path}`}`;
  }
}
