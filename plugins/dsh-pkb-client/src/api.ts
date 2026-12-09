const PREFIX = '/dsh-pkb'

async function json<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`${PREFIX}${path}`, {
    cache: 'no-store',
    ...init,
    headers: {
      'content-type': 'application/json',
      ...(init?.headers ?? {}),
    },
  })
  const body = (await response.json()) as T & { error?: string }
  if (!response.ok) {
    throw new Error(body.error ?? `PKB request failed: ${response.status}`)
  }
  return body
}

export function listDocuments() {
  return json<{ documents: Array<{ path: string; status: string; hash?: string; kind?: string }> }>('/documents')
}

export function listMemory() {
  return json<{ memories: Array<{ id: string; text: string; pinned: boolean; scope?: string }> }>('/memory')
}

export function ingestText(payload: { name: string; text: string; kind?: string }) {
  return json('/ingest-text', { method: 'POST', body: JSON.stringify(payload) })
}

export function setPin(id: string, pinned: boolean) {
  return json('/pin', { method: 'POST', body: JSON.stringify({ id, pinned }) })
}

export function search(query: string) {
  return json<{ hits: Array<{ path: string; score?: number }> }>('/search', {
    method: 'POST',
    body: JSON.stringify({ query }),
  })
}

export interface AsrStatus {
  enabled: boolean
  endpoint?: string
  reachable?: boolean
  model?: string
}

export interface GlossaryResult {
  prompt: string
  terms: string[]
  estimated_tokens: number
  budget_tokens: number
}

export interface TranscriptionResult {
  text: string
  prompt_used?: string
  glossary_terms?: string[]
  duration_ms?: number
  model?: string
}

export function getAsrStatus() {
  return json<AsrStatus>('/asr/status')
}

export function getGlossary(budgetTokens?: number) {
  const query = budgetTokens === undefined ? '' : `?budget_tokens=${encodeURIComponent(String(budgetTokens))}`
  return json<GlossaryResult>(`/glossary${query}`)
}

export function transcribeVoice(payload: {
  audioBase64: string
  filename?: string
  mimeType?: string
  prompt?: string
  hotwords?: string
  useGlossary?: boolean
  budgetTokens?: number
}) {
  return json<TranscriptionResult>('/asr/transcribe', {
    method: 'POST',
    body: JSON.stringify(payload),
  })
}

export function promoteToMemory(payload: { path: string; text: string; scope?: 'global' | 'project' }) {
  return json('/promote-memory', { method: 'POST', body: JSON.stringify(payload) })
}

export function rememberText(payload: { text: string; scope?: 'global' | 'project'; source?: string }) {
  return json('/remember', { method: 'POST', body: JSON.stringify(payload) })
}
