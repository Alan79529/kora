const PREFIX = '/plugins/dsh-pkb'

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
