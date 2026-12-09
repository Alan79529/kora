export interface AsrConfig {
  enabled?: boolean
  endpoint?: string
  model?: string
  language?: string
  vadFilter?: boolean
  glossaryBudgetTokens?: number
  timeoutMs?: number
}

export interface ResolvedAsrConfig {
  enabled: boolean
  endpoint: string
  model: string
  language: string
  vadFilter: boolean
  glossaryBudgetTokens: number
  timeoutMs: number
}

export interface AsrStatus {
  enabled: boolean
  endpoint: string
  reachable: boolean
  model?: string
}

export interface AsrTranscribeInput {
  audioBuffer: Uint8Array
  filename: string
  mimeType?: string
  prompt?: string
  hotwords?: string
  language?: string
  vadFilter?: boolean
}

export interface AsrTranscriptionResult {
  text: string
  model?: string
}

const DEFAULT_ENDPOINT = 'http://127.0.0.1:8000/v1/audio/transcriptions'

export function resolveAsrConfig(config?: AsrConfig): ResolvedAsrConfig {
  const envFlag = process.env.DSH_PKB_ASR_ENABLED
  const envEnabled = envFlag === '1' || envFlag?.toLowerCase() === 'true'
  const timeoutMs = positiveInt(config?.timeoutMs, 30_000)
  return {
    enabled: config?.enabled ?? envEnabled,
    endpoint: config?.endpoint || process.env.DSH_PKB_ASR_ENDPOINT || DEFAULT_ENDPOINT,
    model: config?.model || 'whisper-cs-asr',
    language: config?.language || 'zh',
    vadFilter: config?.vadFilter ?? true,
    glossaryBudgetTokens: positiveInt(config?.glossaryBudgetTokens, 180),
    timeoutMs,
  }
}

export async function checkAsrHealth(cfg: ResolvedAsrConfig): Promise<AsrStatus> {
  if (!cfg.enabled) {
    return { enabled: false, endpoint: cfg.endpoint, reachable: false }
  }
  const timeoutMs = Math.min(cfg.timeoutMs, 2_000)
  try {
    const healthUrl = new URL('/health', new URL(cfg.endpoint).origin).toString()
    const response = await fetch(healthUrl, { signal: AbortSignal.timeout(timeoutMs) })
    await response.arrayBuffer().catch(() => undefined)
    return {
      enabled: true,
      endpoint: cfg.endpoint,
      reachable: response.ok,
      model: cfg.model,
    }
  } catch {
    return {
      enabled: true,
      endpoint: cfg.endpoint,
      reachable: false,
      model: cfg.model,
    }
  }
}

export async function transcribeWithAsr(
  cfg: ResolvedAsrConfig,
  input: AsrTranscribeInput,
): Promise<AsrTranscriptionResult> {
  const form = new FormData()
  const bytes = new Uint8Array(input.audioBuffer.byteLength)
  bytes.set(input.audioBuffer)
  const mimeType = input.mimeType || 'application/octet-stream'
  form.append('file', new Blob([bytes], { type: mimeType }), input.filename)
  form.append('model', cfg.model)
  form.append('language', input.language || cfg.language)
  form.append('vad_filter', String(input.vadFilter ?? cfg.vadFilter))
  form.append('response_format', 'json')
  if (input.prompt && input.prompt.trim().length > 0) {
    form.append('prompt', input.prompt)
  }
  if (input.hotwords && input.hotwords.trim().length > 0) {
    form.append('hotwords', input.hotwords)
  }
  const response = await fetch(cfg.endpoint, {
    method: 'POST',
    body: form,
    signal: AbortSignal.timeout(cfg.timeoutMs),
  })
  if (!response.ok) {
    const detail = await response.text().catch(() => '')
    throw new Error(`ASR transcription failed: ${response.status} ${detail}`.trim())
  }
  const payload = (await response.json()) as { text?: unknown; model?: unknown }
  if (typeof payload.text !== 'string') {
    throw new Error('ASR response missing text')
  }
  return {
    text: payload.text,
    model: typeof payload.model === 'string' ? payload.model : undefined,
  }
}

function positiveInt(value: number | undefined, fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) {
    return fallback
  }
  return Math.floor(value)
}
