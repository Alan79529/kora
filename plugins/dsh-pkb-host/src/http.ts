import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import type { IncomingMessage, ServerResponse } from 'node:http'
import os from 'node:os'
import path from 'node:path'

import { checkAsrHealth, resolveAsrConfig, transcribeWithAsr, type AsrConfig } from './asr.ts'
import type { Context, WebServer } from './types.ts'

const PREFIX = '/dsh-pkb'
const MAX_BODY_BYTES = 1024 * 1024
const MAX_AUDIO_BODY_BYTES = 15 * 1024 * 1024
const ASR_DISABLED_ERROR = 'ASR is disabled. Enable config.asr.enabled or DSH_PKB_ASR_ENABLED=1.'

export interface SidecarRequester {
  request(method: string, params?: Record<string, unknown>): Promise<unknown>
}

export interface PkbRouteOptions {
  asr?: AsrConfig
  onMemoryChanged?: () => void
}

interface GlossaryResult {
  prompt?: string
  terms?: unknown
}

async function readBody(req: IncomingMessage, maxBytes: number): Promise<string> {
  const chunks: Buffer[] = []
  let size = 0
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)
    size += buf.length
    if (size > maxBytes) {
      throw new Error('request body too large')
    }
    chunks.push(buf)
  }
  return Buffer.concat(chunks).toString('utf8')
}

function send(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, {
    'content-type': 'application/json; charset=utf-8',
    'cache-control': 'no-store',
  })
  res.end(JSON.stringify(body))
}

function isScope(value: unknown): value is 'global' | 'project' {
  return value === 'global' || value === 'project'
}

function decodeAudioBase64(value: string): Buffer | undefined {
  const trimmed = value.trim()
  if (!trimmed || trimmed.length % 4 === 1 || !/^[A-Za-z0-9+/]+={0,2}$/.test(trimmed)) {
    return undefined
  }
  const decoded = Buffer.from(trimmed, 'base64')
  if (decoded.length === 0) {
    return undefined
  }
  const canonical = decoded.toString('base64').replace(/=+$/u, '')
  if (canonical !== trimmed.replace(/=+$/u, '')) {
    return undefined
  }
  return decoded
}

function stringTerms(value: unknown): string[] {
  if (!Array.isArray(value)) {
    return []
  }
  return value.filter((item): item is string => typeof item === 'string')
}

async function readJson(req: IncomingMessage, maxBytes: number): Promise<unknown> {
  const raw = await readBody(req, maxBytes)
  if (!raw.trim()) {
    return {}
  }
  return JSON.parse(raw) as unknown
}

export async function handlePkbRequest(
  sidecar: SidecarRequester,
  req: IncomingMessage,
  res: ServerResponse,
  options?: PkbRouteOptions,
): Promise<void> {
  const url = new URL(req.url ?? '/', 'http://pkb.local')
  const route = url.pathname
  const method = (req.method ?? 'GET').toUpperCase()
  const asr = resolveAsrConfig(options?.asr)
  try {
    if (method === 'GET' && route === `${PREFIX}/status`) {
      send(res, 200, await sidecar.request('status', {}))
      return
    }
    if (method === 'GET' && route === `${PREFIX}/documents`) {
      send(res, 200, await sidecar.request('list_documents', {}))
      return
    }
    if (method === 'GET' && route === `${PREFIX}/memory`) {
      send(res, 200, await sidecar.request('list_memory', {}))
      return
    }
    if (method === 'GET' && route === `${PREFIX}/digest`) {
      const budget = Number(url.searchParams.get('budget_chars') ?? 2000)
      send(res, 200, await sidecar.request('memory_digest', { budget_chars: budget }))
      return
    }
    if (method === 'GET' && route === `${PREFIX}/glossary`) {
      const rawBudget = url.searchParams.get('budget_tokens')
      const params: Record<string, unknown> = {}
      if (rawBudget !== null && rawBudget.trim() !== '') {
        const budget = Number(rawBudget)
        if (!Number.isFinite(budget)) {
          send(res, 400, { error: 'invalid budget_tokens' })
          return
        }
        params.budget_tokens = budget
      }
      send(res, 200, await sidecar.request('domain_glossary', params))
      return
    }
    if (method === 'GET' && route === `${PREFIX}/asr/status`) {
      send(res, 200, await checkAsrHealth(asr))
      return
    }
    if (method === 'POST' && route === `${PREFIX}/search`) {
      const body = (await readJson(req, MAX_BODY_BYTES)) as { query?: string }
      send(res, 200, await sidecar.request('search', { query: body.query ?? '' }))
      return
    }
    if (method === 'POST' && route === `${PREFIX}/ingest-text`) {
      const body = (await readJson(req, MAX_BODY_BYTES)) as { name?: string; text?: string; kind?: string }
      if (!body.name || typeof body.text !== 'string') {
        send(res, 400, { error: 'name and text are required' })
        return
      }
      const fileName = path.basename(body.name)
      if (!fileName || fileName === '.' || fileName === '..') {
        send(res, 400, { error: 'invalid name' })
        return
      }
      const dir = await mkdtemp(path.join(os.tmpdir(), 'pkb-upload-'))
      const dest = path.join(dir, fileName)
      try {
        await writeFile(dest, body.text, 'utf8')
        send(res, 200, await sidecar.request('ingest', { path: dest, kind: body.kind ?? 'note' }))
      } finally {
        await rm(dir, { recursive: true, force: true })
      }
      return
    }
    if (method === 'POST' && route === `${PREFIX}/pin`) {
      const body = (await readJson(req, MAX_BODY_BYTES)) as { id?: string; pinned?: boolean }
      if (!body.id || typeof body.pinned !== 'boolean') {
        send(res, 400, { error: 'id and pinned are required' })
        return
      }
      send(res, 200, await sidecar.request('set_pin', { id: body.id, pinned: body.pinned }))
      return
    }
    if (method === 'POST' && route === `${PREFIX}/remember`) {
      const body = (await readJson(req, MAX_BODY_BYTES)) as { text?: unknown; scope?: unknown; source?: unknown }
      if (typeof body.text !== 'string' || body.text.trim().length === 0) {
        send(res, 400, { error: 'text is required' })
        return
      }
      if (body.scope !== undefined && !isScope(body.scope)) {
        send(res, 400, { error: 'invalid scope' })
        return
      }
      const params: Record<string, unknown> = { text: body.text }
      if (isScope(body.scope)) {
        params.scope = body.scope
      }
      if (typeof body.source === 'string') {
        params.source = body.source
      }
      const result = await sidecar.request('remember', params)
      options?.onMemoryChanged?.()
      send(res, 200, result)
      return
    }
    if (method === 'POST' && route === `${PREFIX}/promote-memory`) {
      const body = (await readJson(req, MAX_BODY_BYTES)) as { path?: unknown; text?: unknown; scope?: unknown }
      if (typeof body.path !== 'string' || body.path.trim().length === 0 || typeof body.text !== 'string') {
        send(res, 400, { error: 'path and text are required' })
        return
      }
      if (body.scope !== undefined && !isScope(body.scope)) {
        send(res, 400, { error: 'invalid scope' })
        return
      }
      const params: Record<string, unknown> = { path: body.path, text: body.text }
      if (isScope(body.scope)) {
        params.scope = body.scope
      }
      const result = await sidecar.request('promote_to_memory', params)
      options?.onMemoryChanged?.()
      send(res, 200, result)
      return
    }
    if (method === 'POST' && route === `${PREFIX}/asr/transcribe`) {
      if (!asr.enabled) {
        send(res, 503, { error: ASR_DISABLED_ERROR })
        return
      }
      const body = (await readJson(req, MAX_AUDIO_BODY_BYTES)) as {
        audioBase64?: unknown
        filename?: unknown
        mimeType?: unknown
        prompt?: unknown
        hotwords?: unknown
        useGlossary?: unknown
        budgetTokens?: unknown
      }
      if (typeof body.audioBase64 !== 'string') {
        send(res, 400, { error: 'audioBase64 is required' })
        return
      }
      const audio = decodeAudioBase64(body.audioBase64)
      if (!audio) {
        send(res, 400, { error: 'invalid audioBase64' })
        return
      }
      let glossaryPrompt = ''
      let glossaryTerms: string[] = []
      if (body.useGlossary !== false) {
        const budget =
          typeof body.budgetTokens === 'number' && Number.isFinite(body.budgetTokens)
            ? body.budgetTokens
            : asr.glossaryBudgetTokens
        const glossary = (await sidecar.request('domain_glossary', { budget_tokens: budget })) as GlossaryResult
        glossaryPrompt = typeof glossary.prompt === 'string' ? glossary.prompt : ''
        glossaryTerms = stringTerms(glossary.terms)
      }
      const userPrompt = typeof body.prompt === 'string' ? body.prompt.trim() : ''
      const promptUsed = [glossaryPrompt.trim(), userPrompt].filter((part) => part.length > 0).join('\n')
      const started = Date.now()
      const transcript = await transcribeWithAsr(asr, {
        audioBuffer: audio,
        filename: typeof body.filename === 'string' && body.filename.trim() ? body.filename.trim() : 'voice.webm',
        mimeType: typeof body.mimeType === 'string' && body.mimeType.trim() ? body.mimeType.trim() : 'audio/webm',
        prompt: promptUsed || undefined,
        hotwords: typeof body.hotwords === 'string' && body.hotwords.trim() ? body.hotwords.trim() : undefined,
        language: asr.language,
        vadFilter: asr.vadFilter,
      })
      send(res, 200, {
        text: transcript.text,
        prompt_used: promptUsed,
        glossary_terms: glossaryTerms,
        duration_ms: Date.now() - started,
        model: transcript.model ?? asr.model,
      })
      return
    }
    send(res, 404, { error: 'not found' })
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    const status = message.includes('too large') ? 413 : error instanceof SyntaxError ? 400 : 500
    send(res, status, { error: message })
  }
}

export function registerPkbRoutes(ctx: Context, sidecar: SidecarRequester, options?: PkbRouteOptions): void {
  let mounted = false
  const mount = (): void => {
    if (mounted) {
      return
    }
    const web = (ctx.get('webServer') ?? ctx.get('httpServer')) as WebServer | undefined
    if (!web || typeof web.register !== 'function') {
      return
    }
    mounted = true
    ctx.effect(
      () =>
        web.register({
          kind: 'prefix',
          path: PREFIX,
          handler: (req, res) => {
            void handlePkbRequest(sidecar, req as IncomingMessage, res as ServerResponse, options)
          },
        }),
      'dsh-pkb: http bridge',
    )
  }
  mount()
  if (mounted) {
    return
  }
  const ctxWithOn = ctx as Context & { on?: (event: string, listener: (name: unknown) => void) => () => void }
  if (typeof ctxWithOn.on !== 'function') {
    return
  }
  ctx.effect(() => {
    return ctxWithOn.on?.('internal/service', (name) => {
      if (name === 'webServer' || name === 'httpServer') {
        mount()
      }
    })
  }, 'dsh-pkb: wait for http')
}
