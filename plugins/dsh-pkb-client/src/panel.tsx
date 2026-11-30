import { useCallback, useEffect, useState, type ChangeEvent, type FormEvent } from 'react'

import { ingestText, listDocuments, listMemory, search, setPin } from './api.ts'
import { panelView, type DocumentRow, type MemoryRow, type SearchHit } from './panel-state.ts'

export function PkbPanel() {
  const [documents, setDocuments] = useState<DocumentRow[]>([])
  const [memories, setMemories] = useState<MemoryRow[]>([])
  const [hits, setHits] = useState<SearchHit[]>([])
  const [query, setQuery] = useState('')
  const [error, setError] = useState<string | undefined>()
  const [busy, setBusy] = useState(false)

  const reload = useCallback(async () => {
    const [docs, mem] = await Promise.all([listDocuments(), listMemory()])
    setDocuments(docs.documents ?? [])
    setMemories(mem.memories ?? [])
  }, [])

  useEffect(() => {
    void reload().catch((caught: unknown) => {
      setError(caught instanceof Error ? caught.message : String(caught))
    })
  }, [reload])

  const view = panelView({ documents, memories, hits, query })

  async function onUpload(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0]
    if (!file) {
      return
    }
    setBusy(true)
    setError(undefined)
    try {
      const text = await file.text()
      await ingestText({ name: file.name, text, kind: 'note' })
      await reload()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setBusy(false)
      event.target.value = ''
    }
  }

  async function onPin(id: string, pinned: boolean) {
    setBusy(true)
    setError(undefined)
    try {
      await setPin(id, pinned)
      await reload()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setBusy(false)
    }
  }

  async function onSearch(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setError(undefined)
    try {
      const result = await search(query)
      setHits(result.hits ?? [])
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="dsh-pkb-panel" aria-label="Personal knowledge base">
      <header>
        <h1>PKB</h1>
        {view.showUpload ? (
          <label>
            Upload
            <input type="file" accept=".md,.txt,.markdown,text/plain" onChange={onUpload} disabled={busy} />
          </label>
        ) : null}
      </header>
      {error ? <p role="alert">{error}</p> : null}
      {view.empty ? (
        <div className="dsh-pkb-empty">
          <h2>{view.emptyTitle}</h2>
          <p>{view.emptyBody}</p>
        </div>
      ) : null}
      <form onSubmit={onSearch}>
        <input
          aria-label="Search knowledge"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="Search knowledge"
        />
        <button type="submit" disabled={busy || query.trim().length === 0}>
          Search
        </button>
      </form>
      {hits.length > 0 ? (
        <section>
          <h2>Hits</h2>
          <ul>
            {hits.map((hit) => (
              <li key={hit.path}>{hit.path}</li>
            ))}
          </ul>
        </section>
      ) : null}
      <section>
        <h2>Knowledge</h2>
        <ul>
          {view.documents.map((doc) => (
            <li key={doc.path}>
              {doc.path} <small>{doc.status}</small>
            </li>
          ))}
        </ul>
      </section>
      <section>
        <h2>Memory</h2>
        <ul>
          {view.memories.map((memory) => (
            <li key={memory.id}>
              <span>{memory.text}</span>
              <button type="button" disabled={busy} onClick={() => void onPin(memory.id, !memory.pinned)}>
                {memory.pinned ? 'Unpin' : 'Pin'}
              </button>
            </li>
          ))}
        </ul>
      </section>
    </section>
  )
}

export function PkbIcon() {
  return (
    <span data-dsh-panel-entry="dsh-pkb" aria-hidden="true">
      PKB
    </span>
  )
}

export function PkbPage() {
  return (
    <div className="dn_page">
      <PkbPanel />
    </div>
  )
}
