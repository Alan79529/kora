import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import type { IncomingMessage, ServerResponse } from 'node:http'
import os from 'node:os'
import path from 'node:path'

import type { Context, WebServer } from './types.ts'
import type { SidecarClient } from './sidecar.ts'

const PREFIX = '/dsh-pkb'
const MAX_BODY_BYTES = 1024 * 1024

async function readBody(req: IncomingMessage): Promise<string> {
  const chunks: Buffer[] = []
  let size = 0
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)
    size += buf.length
    if (size > MAX_BODY_BYTES) {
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

async function handle(
  sidecar: SidecarClient,
  req: IncomingMessage,
  res: ServerResponse,
): Promise<void> {
  const url = new URL(req.url ?? '/', 'http://pkb.local')
  const route = url.pathname
  const method = (req.method ?? 'GET').toUpperCase()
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
    if (method === 'POST' && route === `${PREFIX}/search`) {
      const body = JSON.parse(await readBody(req)) as { query?: string }
      send(res, 200, await sidecar.request('search', { query: body.query ?? '' }))
      return
    }
    if (method === 'POST' && route === `${PREFIX}/ingest-text`) {
      const body = JSON.parse(await readBody(req)) as { name?: string; text?: string; kind?: string }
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
      const body = JSON.parse(await readBody(req)) as { id?: string; pinned?: boolean }
      if (!body.id || typeof body.pinned !== 'boolean') {
        send(res, 400, { error: 'id and pinned are required' })
        return
      }
      send(res, 200, await sidecar.request('set_pin', { id: body.id, pinned: body.pinned }))
      return
    }
    send(res, 404, { error: 'not found' })
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    const status = message.includes('too large') ? 413 : 500
    send(res, status, { error: message })
  }
}

export function registerPkbRoutes(ctx: Context, sidecar: SidecarClient): void {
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
            void handle(sidecar, req as IncomingMessage, res as ServerResponse)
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
