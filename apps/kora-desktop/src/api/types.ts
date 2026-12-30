export type SearchMode = "hybrid" | "bm25" | "vector";
export type FindScope = "all" | "notes" | "memories";

export type MemoryKind = "profile" | "preference" | "principle" | "conclusion" | "fact";

export type MemoryStatus = "inbox" | "active" | "superseded" | "archived";

export type DenoiseMode = "none" | "spectral";

export interface SpaceSummary {
  space: string;
  note_count: number;
}

export interface ReindexProgress {
  active: boolean;
  completed: number;
  total: number;
  embedder_model: string;
}

export interface HealthResponse {
  kora_home: string;
  note_count: number;
  active_memory_count: number;
  inbox_count: number;
  entity_count: number;
  edge_count: number;
  spaces: SpaceSummary[];
  embedder_model: string;
  gate_model?: string | null;
  asr_server_url: string;
  asr_ws_url?: string;
  version: string;
  indexing?: ReindexProgress;
  state_fingerprint?: string;
}

export type AgentClientStatus = "connected" | "available" | "not_found";
export type AgentSkillStatus = "synced" | "outdated" | "missing" | "unsupported";
export type AgentConfigFormat = "json" | "toml" | "opencode_json";

export interface AgentClientInfo {
  id: string;
  name: string;
  config_path: string;
  status: AgentClientStatus;
  command_in_use: string | null;
  has_space_warning: boolean;
  config_format?: AgentConfigFormat;
  skill_status?: AgentSkillStatus;
  skill_path?: string | null;
  post_connect_hint?: string | null;
}

export interface SkillSyncReport {
  updated_clients: string[];
  paths_written: string[];
}

export interface AgentConnectResult {
  client: AgentClientInfo;
  backup_path: string | null;
  command_written: string;
  skill_installed_path?: string | null;
}

export interface PathRegisterResult {
  added: boolean;
  already_present: boolean;
  directory: string;
  message: string;
}

export interface MemoryBriefing {
  markdown: string;
  token_estimate: number;
  pinned_count: number;
  active_included: number;
  inbox_pending: number;
}

export interface GlossaryEntry {
  term: string;
  score: number;
  source_kind: string;
}

export interface GlossaryResponse {
  terms: string[];
  entries: GlossaryEntry[];
  prompt: string;
  hotwords?: string;
  token_estimate: number;
}

export interface BacklinkRef {
  doc_id: string;
  title: string;
  space: string;
}

export interface VoiceNoteMeta {
  doc_id: string;
  asr_raw: string;
  asr_model: string;
  speaker_profile: string;
  prompt_used: string;
  feedback_sent: boolean;
  created_at: string;
}

export interface WikilinkSuggestion {
  term: string;
  target_doc_id: string | null;
  occurrences: number;
}

export interface NoteRecord {
  id: string;
  title: string;
  space: string;
  kind: string;
  rel_path: string;
  tags: string[];
  source: string;
  content_hash: string;
  char_count: number;
  created_at: string;
  updated_at: string;
}

export interface NoteDetail {
  meta: NoteRecord;
  body: string;
  wikilinks: string[];
  backlinks?: BacklinkRef[];
  voice_meta?: VoiceNoteMeta | null;
}

export interface NoteBody {
  title: string;
  body: string;
  space: string;
  tags: string[];
  source: string;
}

export interface SearchHit {
  doc_id: string;
  title: string;
  space: string;
  chunk_index: number;
  heading: string;
  snippet: string;
  score: number;
  bm25_rank: number | null;
  vector_rank: number | null;
  tags: string[];
}

export interface SearchResponse {
  query: string;
  mode: SearchMode;
  hits: SearchHit[];
}

export interface UnifiedFindResult {
  notes: SearchHit[];
  recent_notes: NoteRecord[];
  memories: MemoryHit[];
  related_entities: GraphNode[];
}

export interface MemoryRecord {
  id: string;
  text: string;
  kind: MemoryKind;
  space: string;
  status: MemoryStatus;
  pinned: boolean;
  importance: number;
  decay_half_life_days: number;
  access_count: number;
  last_accessed_at: string;
  source_agent: string;
  source_doc_ids: string[];
  superseded_by: string | null;
  search_tokens: string;
  created_at: string;
  updated_at: string;
  effective_strength: number;
}

export interface ConflictCandidate {
  memory: MemoryRecord;
  similarity: number;
}

export interface SourceDocRef {
  id: string;
  title: string;
  space: string;
}

export interface InboxItem {
  memory: MemoryRecord;
  conflict_candidates: ConflictCandidate[];
  source_docs?: SourceDocRef[];
}

export interface MemoryHit {
  memory: MemoryRecord;
  score: number;
}

export interface CreateMemoryBody {
  text: string;
  kind?: string;
  space?: string;
  importance?: number;
  source_agent?: string;
  source_doc_ids?: string[];
  supersedes_hint?: string;
  pinned?: boolean;
}

export interface UpdateMemoryBody {
  text?: string;
  kind?: string;
  space?: string;
  pinned?: boolean;
}

export interface ApproveInboxBody {
  text?: string;
  space?: string;
  kind?: string;
  pinned?: boolean;
  supersedes_id?: string;
}

export interface GraphNode {
  id: string;
  name: string;
  kind: string;
  space: string;
  mention_count: number;
  doc_ids: string[];
  memory_ids: string[];
}

export interface GraphEdge {
  src_id: string;
  dst_id: string;
  relation: string;
  weight: number;
}

export interface GraphSnapshot {
  nodes: GraphNode[];
  edges: GraphEdge[];
}

export interface GraphNeighborhood {
  matched: GraphNode;
  nodes: GraphNode[];
  edges: GraphEdge[];
  doc_ids: string[];
  memory_ids: string[];
}

export interface AsrHealth {
  reachable: boolean;
  asr_server_url: string;
  asr_ws_url?: string;
  loaded?: boolean | null;
  model?: string | null;
  model_path?: string | null;
  device?: string | null;
  compute_type?: string | null;
  vram_mb?: number | null;
  cold_start_sec?: number | null;
  speaker_encoder?: string | null;
  upstream: unknown;
}

export interface AsrSwitchResponse {
  ok: boolean;
  model?: string | null;
  model_path?: string | null;
  vram_mb?: number | null;
  upstream: unknown;
}

export interface SpeakerProfileInfo {
  name: string;
  sample_count?: number;
  created_at?: string;
}

export interface SpeakerDiagnostics {
  kept: number | null;
  rejected: number | null;
  mean_similarity: number | null;
}

export interface ImportFolderRequest {
  path: string;
  space?: string;
  max_files?: number;
}

export interface FolderImportReport {
  imported: number;
  skipped_unchanged: number;
  failed: number;
  doc_ids: string[];
  errors: string[];
}

export interface TranscribeResponse {
  transcript: string;
  glossary_used: string;
  hotwords_used?: string;
  asr_model?: string | null;
  speaker_diagnostics?: SpeakerDiagnostics | null;
  saved_note: NoteDetail | null;
  upstream: unknown;
}

export interface AsrFeedbackBody {
  asr_raw: string;
  user_corrected: string;
  speaker_profile?: string;
  domain?: string;
  prompt_used?: string;
  doc_id?: string;
}

export interface AsrFeedbackResponse {
  ok: boolean;
  upstream: unknown;
}

export interface DeletedBody {
  deleted: boolean;
  id: string;
}

export interface RejectedBody {
  rejected: boolean;
  id: string;
}

export interface ImportNoteInput {
  file: File;
  space?: string;
  title?: string;
}

export interface TranscribeInput {
  file: Blob;
  filename: string;
  space?: string;
  active_doc_id?: string;
  speaker_profile?: string;
  denoise?: DenoiseMode | string;
  save_as_note?: boolean;
  language?: string;
  prompt?: string;
  hotwords?: string;
  glossary_postprocess?: boolean;
  title?: string;
}

export interface AsrConfigResponse {
  asr_server_url: string;
  asr_ws_url: string;
}

export interface GraphRebuildReport {
  notes_indexed: number;
  memories_indexed: number;
  entity_count: number;
  edge_count: number;
}

export interface ClipUrlInput {
  url: string;
  space?: string;
  tags?: string[];
  title?: string;
}

export interface ClipUrlResponse {
  note: NoteDetail;
  url: string;
  title: string;
  char_count: number;
}

export interface EmbeddingReindexReport {
  chunks_reindexed: number;
  memories_reindexed: number;
  embedder_model: string;
  dim: number;
}

export interface DesktopInfo {
  api_base_url: string;
  kora_home: string;
  mcp_exe_path: string;
  version: string;
}

export interface DiscoveredModel {
  name: string;
  display_name?: string;
  tier?: string;
  path: string;
  size_mb: number;
  recommended: boolean;
}

export interface VoiceEngineConfig {
  repo_path: string;
  model_path: string;
  port: number;
  extra_model_dirs: string[];
}

export interface VoiceEngineDiscovery {
  models: DiscoveredModel[];
  default_repo_path: string;
  config: VoiceEngineConfig;
}

export interface VoiceEngineStatus {
  running: boolean;
  managed_by_self?: boolean;
  shared_instance?: boolean;
  pid: number | null;
  port: number;
  model_path: string;
  repo_path: string;
  asr_url: string;
  last_error: string | null;
  logs: string[];
}

export interface GraphQuery {
  space?: string;
  max_nodes?: number;
  include_notes?: boolean;
  min_mentions?: number;
  kinds?: string[];
}

export interface IngestSourceStatus {
  source: string;
  detected: boolean;
  event_count: number;
  pending_count: number;
  last_event_at: string | null;
}

export interface IngestStatusResponse {
  total_events: number;
  pending_dream_events: number;
  secrets_redacted_total: number;
  sources: IngestSourceStatus[];
  gate_active: boolean;
  gate_model?: string | null;
}

export interface IngestSyncReport {
  scanned: number;
  inserted: number;
  skipped_duplicates: number;
  secrets_redacted: number;
}

export interface MemoryRelationItem {
  id?: string;
  src_id: string;
  dst_id: string;
  view: string;
  relation: string;
  weight?: number;
  peer_id?: string | null;
  peer_text?: string | null;
}

export interface WhisperCorrectionPair {
  event_id: string;
  occurred_at: string;
  raw_asr: string;
  corrected: string;
  domain_terms: string[];
}

export interface WhisperPairsResponse {
  count: number;
  pairs: WhisperCorrectionPair[];
}

export type DoctorOverallStatus = "ok" | "warning" | "error";

export interface DoctorFinding {
  severity: "error" | "warning" | "info";
  code: string;
  title: string;
  detail: string;
  hint: string;
}

export interface DoctorReport {
  overall_status: DoctorOverallStatus;
  findings: DoctorFinding[];
  markdown: string;
  [key: string]: unknown;
}
