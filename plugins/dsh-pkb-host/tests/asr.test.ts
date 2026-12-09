import { Readable } from 'node:stream'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import type { IncomingMessage, ServerResponse } from 'node:http'

import { afterEach, describe, expect, it } from 'vitest'

import { resolveAsrConfig } from '../src/asr.ts'
import { handlePkbRequest, type PkbRouteOptions, type SidecarRequester } from '../src/http.ts'

interface CapturedCall {
  method: string
  params: Record<string, unknown>
}

function fakeSidecar(routes: Record<string, (params: Record<string, unknown>) => unknown>): {
  sidecar: SidecarRequester
  calls: CapturedCall[]
} {
  const calls: CapturedCall[] = []
  return {
    calls,
    sidecar: {
      async request(method, params = {}) {
        calls.push({ method, params })
        const handler = routes[method]
        if (!handler) {
          throw new Error(`unexpected sidecar method ${method}`)
        }
        return handler(params)
      },
    },
  }
}

function createResponse() {
  return {
    statusCode: 0,
    payload: '',
    writeHead(code: number) {
      this.statusCode = code
    },
    end(body?: string) {
      this.payload = body ?? ''
    },
  }
}

async function invoke(
  sidecar: SidecarRequester,
  method: string,
  url: string,
  options?: PkbRouteOptions,
  body?: string,
): Promise<{ status: number; json: Record<string, unknown> }> {
  const stream = Readable.from(body ? [Buffer.from(body)] : [])
  const req = Object.assign(stream, { method, url }) as IncomingMessage
  const res = createResponse()
  await handlePkbRequest(sidecar, req, res as unknown as ServerResponse, options)
  return {
    status: res.statusCode,
    json: res.payload ? (JSON.parse(res.payload) as Record<string, unknown>) : {},
  }
}

function parseMultipart(contentType: string, body: Buffer): Record<string, { filename?: string; text: string; data: Buffer }> {
  const match = /boundary=(?:"([^"]+)"|([^;\s]+))/i.exec(contentType)
  const boundary = match?.[1] ?? match?.[2]
  if (!boundary) {
    throw new Error(`missing multipart boundary: ${contentType}`)
  }
  const marker = Buffer.from(`--${boundary}`)
  const fields: Record<string, { filename?: string; text: string; data: Buffer }> = {}
  let cursor = 0
  while (cursor < body.length) {
    const at = body.indexOf(marker, cursor)
    if (at < 0) {
      break
    }
    let next = at + marker.length
    if (body.subarray(next, next + 2).toString() === '--') {
      break
    }
    if (body.subarray(next, next + 2).toString() === '\r\n') {
      next += 2
    }
    const following = body.indexOf(marker, next)
    if (following < 0) {
      break
    }
    let chunk = body.subarray(next, following)
    if (chunk.subarray(chunk.length - 2).toString() === '\r\n') {
      chunk = chunk.subarray(0, chunk.length - 2)
    }
    const splitAt = chunk.indexOf('\r\n\r\n')
    if (splitAt >= 0) {
      const headers = chunk.subarray(0, splitAt).toString('utf8')
      const data = chunk.subarray(splitAt + 4)
      const name = /name="([^"]*)"/.exec(headers)?.[1]
      if (name) {
        fields[name] = {
          filename: /filename="([^"]*)"/.exec(headers)?.[1],
          text: data.toString('utf8'),
          data,
        }
      }
    }
    cursor = following
  }
  return fields
}

describe('resolveAsrConfig', () => {
  const previousEnabled = process.env.DSH_PKB_ASR_ENABLED
  const previousEndpoint = process.env.DSH_PKB_ASR_ENDPOINT

  afterEach(() => {
    if (previousEnabled === undefined) {
      delete process.env.DSH_PKB_ASR_ENABLED
    } else {
      process.env.DSH_PKB_ASR_ENABLED = previousEnabled
    }
    if (previousEndpoint === undefined) {
      delete process.env.DSH_PKB_ASR_ENDPOINT
    } else {
      process.env.DSH_PKB_ASR_ENDPOINT = previousEndpoint
    }
  })

  it('defaults to a disabled local whisper endpoint', () => {
    delete process.env.DSH_PKB_ASR_ENABLED
    delete process.env.DSH_PKB_ASR_ENDPOINT
    const cfg = resolveAsrConfig()
    expect(cfg.enabled).toBe(false)
    expect(cfg.endpoint).toBe('http://127.0.0.1:8000/v1/audio/transcriptions')
    expect(cfg.model).toBe('whisper-cs-asr')
    expect(cfg.language).toBe('zh')
    expect(cfg.vadFilter).toBe(true)
    expect(cfg.glossaryBudgetTokens).toBe(180)
    expect(cfg.timeoutMs).toBe(30000)
  })

  it('enables ASR from DSH_PKB_ASR_ENABLED and lets explicit config win', () => {
    process.env.DSH_PKB_ASR_ENABLED = '1'
    process.env.DSH_PKB_ASR_ENDPOINT = 'http://127.0.0.1:9/v1/audio/transcriptions'
    expect(resolveAsrConfig().enabled).toBe(true)
    expect(resolveAsrConfig().endpoint).toBe('http://127.0.0.1:9/v1/audio/transcriptions')
    process.env.DSH_PKB_ASR_ENABLED = 'true'
    expect(resolveAsrConfig().enabled).toBe(true)
    const explicit = resolveAsrConfig({
      enabled: false,
      endpoint: 'http://127.0.0.1:10/v1/audio/transcriptions',
      model: 'custom',
      language: 'en',
      vadFilter: false,
      glossaryBudgetTokens: 40,
      timeoutMs: 1500,
    })
    expect(explicit.enabled).toBe(false)
    expect(explicit.endpoint).toBe('http://127.0.0.1:10/v1/audio/transcriptions')
    expect(explicit.model).toBe('custom')
    expect(explicit.language).toBe('en')
    expect(explicit.vadFilter).toBe(false)
    expect(explicit.glossaryBudgetTokens).toBe(40)
    expect(explicit.timeoutMs).toBe(1500)
  })
})

describe('PKB HTTP bridge', () => {
  it('keeps ASR disabled with zero network calls and leaves existing routes working', async () => {
    const originalFetch = globalThis.fetch
    let networkCalls = 0
    globalThis.fetch = async () => {
      networkCalls += 1
      throw new Error('unexpected network call')
    }
    const { sidecar, calls } = fakeSidecar({
      status: () => ({ ok: true, ready: true }),
      search: (params) => ({ hits: [{ path: 'notes/a.md', query: params.query }] }),
    })
    const options: PkbRouteOptions = {
      asr: { enabled: false, endpoint: 'http://127.0.0.1:9/v1/audio/transcriptions' },
    }
    try {
      const status = await invoke(sidecar, 'GET', '/dsh-pkb/asr/status', options)
      expect(status.status).toBe(200)
      expect(status.json).toEqual({
        enabled: false,
        endpoint: 'http://127.0.0.1:9/v1/audio/transcriptions',
        reachable: false,
      })

      const audio = Buffer.from('not-audio').toString('base64')
      const transcribe = await invoke(
        sidecar,
        'POST',
        '/dsh-pkb/asr/transcribe',
        options,
        JSON.stringify({ audioBase64: audio, useGlossary: true }),
      )
      expect(transcribe.status).toBe(503)
      expect(transcribe.json).toEqual({
        error: 'ASR is disabled. Enable config.asr.enabled or DSH_PKB_ASR_ENABLED=1.',
      })

      const pkb = await invoke(sidecar, 'GET', '/dsh-pkb/status', options)
      expect(pkb.status).toBe(200)
      expect(pkb.json).toMatchObject({ ok: true })
      const search = await invoke(
        sidecar,
        'POST',
        '/dsh-pkb/search',
        options,
        JSON.stringify({ query: 'Tantivy' }),
      )
      expect(search.status).toBe(200)
      expect(search.json).toMatchObject({ hits: [{ path: 'notes/a.md' }] })
      expect(calls.map((call) => call.method)).toEqual(['status', 'search'])
      expect(networkCalls).toBe(0)
    } finally {
      globalThis.fetch = originalFetch
    }
  })

  it('posts glossary prompt fields to a local whisper server', async () => {
    const captured: Array<Record<string, { filename?: string; text: string; data: Buffer }>> = []
    let healthHits = 0
    const server = http.createServer(async (req, res) => {
      if (req.url === '/health') {
        healthHits += 1
        res.writeHead(200, { 'content-type': 'application/json' })
        res.end(JSON.stringify({ status: 'ok' }))
        return
      }
      const chunks: Buffer[] = []
      for await (const chunk of req) {
        chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk))
      }
      const contentType = req.headers['content-type']
      if (typeof contentType !== 'string') {
        res.writeHead(400)
        res.end('missing content-type')
        return
      }
      captured.push(parseMultipart(contentType, Buffer.concat(chunks)))
      res.writeHead(200, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ text: '会议纪要' }))
    })
    await new Promise<void>((resolve) => {
      server.listen(0, '127.0.0.1', () => resolve())
    })
    const address = server.address() as AddressInfo
    const endpoint = `http://127.0.0.1:${address.port}/v1/audio/transcriptions`
    const { sidecar, calls } = fakeSidecar({
      domain_glossary: () => ({
        prompt: '术语：Tantivy, FastAPI',
        terms: ['Tantivy', 'FastAPI'],
        estimated_tokens: 12,
        budget_tokens: 180,
      }),
    })
    const options: PkbRouteOptions = {
      asr: {
        enabled: true,
        endpoint,
        model: 'whisper-cs-asr',
        language: 'zh',
        vadFilter: true,
        glossaryBudgetTokens: 180,
        timeoutMs: 5000,
      },
    }
    try {
      const health = await invoke(sidecar, 'GET', '/dsh-pkb/asr/status', options)
      expect(health.status).toBe(200)
      expect(health.json).toMatchObject({ enabled: true, reachable: true, endpoint })
      expect(healthHits).toBe(1)

      const audio = Buffer.from('voice-bytes')
      const transcribe = await invoke(
        sidecar,
        'POST',
        '/dsh-pkb/asr/transcribe',
        options,
        JSON.stringify({
          audioBase64: audio.toString('base64'),
          filename: 'voice.webm',
          mimeType: 'audio/webm',
          useGlossary: true,
        }),
      )
      expect(transcribe.status).toBe(200)
      expect(transcribe.json.text).toBe('会议纪要')
      expect(transcribe.json.prompt_used).toBe('术语：Tantivy, FastAPI')
      expect(transcribe.json.glossary_terms).toEqual(['Tantivy', 'FastAPI'])
      expect(transcribe.json.model).toBe('whisper-cs-asr')
      expect(typeof transcribe.json.duration_ms).toBe('number')
      expect(calls.some((call) => call.method === 'domain_glossary' && call.params.budget_tokens === 180)).toBe(true)

      const fields = captured[0]
      expect(fields).toBeDefined()
      expect(fields?.file?.filename).toBe('voice.webm')
      expect(fields?.file?.data.equals(audio)).toBe(true)
      expect(fields?.model?.text).toBe('whisper-cs-asr')
      expect(fields?.prompt?.text).toBe('术语：Tantivy, FastAPI')
      expect(fields?.vad_filter?.text).toBe('true')
      expect(fields?.language?.text).toBe('zh')
      expect(fields?.response_format?.text).toBe('json')

      const merged = await invoke(
        sidecar,
        'POST',
        '/dsh-pkb/asr/transcribe',
        options,
        JSON.stringify({
          audioBase64: audio.toString('base64'),
          filename: 'voice.webm',
          prompt: 'user hint',
          useGlossary: true,
        }),
      )
      expect(merged.status).toBe(200)
      expect(merged.json.prompt_used).toBe('术语：Tantivy, FastAPI\nuser hint')
      expect(captured[1]?.prompt?.text.replace(/\r\n/gu, '\n')).toBe('术语：Tantivy, FastAPI\nuser hint')
    } finally {
      await new Promise<void>((resolve, reject) => {
        server.close((error) => (error ? reject(error) : resolve()))
      })
    }
  })

  it('dispatches glossary and promote-memory and refreshes memory after writes', async () => {
    let memoryChanges = 0
    const { sidecar, calls } = fakeSidecar({
      domain_glossary: (params) => ({
        prompt: '术语：Alpha',
        terms: ['Alpha'],
        estimated_tokens: 5,
        budget_tokens: params.budget_tokens,
      }),
      promote_to_memory: (params) => ({
        id: 'mem-1',
        text: params.text,
        source: `doc:${String(params.path)}`,
        scope: params.scope ?? 'project',
      }),
      remember: (params) => ({ id: 'mem-2', text: params.text, scope: params.scope, source: params.source }),
    })
    const options: PkbRouteOptions = {
      asr: { enabled: false },
      onMemoryChanged: () => {
        memoryChanges += 1
      },
    }

    const glossary = await invoke(sidecar, 'GET', '/dsh-pkb/glossary?budget_tokens=42', options)
    expect(glossary.status).toBe(200)
    expect(glossary.json).toMatchObject({ prompt: '术语：Alpha', budget_tokens: 42 })
    expect(calls[0]).toEqual({ method: 'domain_glossary', params: { budget_tokens: 42 } })

    const missing = await invoke(sidecar, 'POST', '/dsh-pkb/promote-memory', options, JSON.stringify({ text: 'x' }))
    expect(missing.status).toBe(400)
    expect(memoryChanges).toBe(0)

    const promoted = await invoke(
      sidecar,
      'POST',
      '/dsh-pkb/promote-memory',
      options,
      JSON.stringify({ path: 'notes/a.md', text: 'snippet', scope: 'project' }),
    )
    expect(promoted.status).toBe(200)
    expect(promoted.json).toMatchObject({ source: 'doc:notes/a.md', text: 'snippet', scope: 'project' })
    expect(memoryChanges).toBe(1)
    expect(calls.some((call) => call.method === 'promote_to_memory')).toBe(true)

    const remembered = await invoke(
      sidecar,
      'POST',
      '/dsh-pkb/remember',
      options,
      JSON.stringify({ text: 'prefer rustfmt', scope: 'global', source: 'voice' }),
    )
    expect(remembered.status).toBe(200)
    expect(remembered.json).toMatchObject({ text: 'prefer rustfmt', scope: 'global', source: 'voice' })
    expect(memoryChanges).toBe(2)
    expect(calls.at(-1)).toEqual({
      method: 'remember',
      params: { text: 'prefer rustfmt', scope: 'global', source: 'voice' },
    })
  })
})
