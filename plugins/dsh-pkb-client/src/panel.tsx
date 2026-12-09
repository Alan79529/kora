import { useCallback, useEffect, useRef, useState, type ChangeEvent, type FormEvent } from 'react'

import {
  getAsrStatus,
  ingestText,
  listDocuments,
  listMemory,
  promoteToMemory,
  rememberText,
  search,
  setPin,
  transcribeVoice,
} from './api.ts'
import {
  buildPromotePayload,
  buildVoiceNotePayload,
  panelView,
  transitionVoice,
  voiceControlsVisible,
  type DocumentRow,
  type MemoryRow,
  type SearchHit,
  type VoiceState,
} from './panel-state.ts'

function filenameForMime(mime: string): string {
  if (mime.includes('mp4')) {
    return 'voice.mp4'
  }
  if (mime.includes('ogg')) {
    return 'voice.ogg'
  }
  if (mime.includes('wav')) {
    return 'voice.wav'
  }
  return 'voice.webm'
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      const data = String(reader.result ?? '')
      const comma = data.indexOf(',')
      resolve(comma >= 0 ? data.slice(comma + 1) : data)
    }
    reader.onerror = () => reject(reader.error ?? new Error('failed to read audio'))
    reader.readAsDataURL(blob)
  })
}

export function PkbPanel() {
  const [documents, setDocuments] = useState<DocumentRow[]>([])
  const [memories, setMemories] = useState<MemoryRow[]>([])
  const [hits, setHits] = useState<SearchHit[]>([])
  const [query, setQuery] = useState('')
  const [error, setError] = useState<string | undefined>()
  const [busy, setBusy] = useState(false)
  const [asrStatus, setAsrStatus] = useState<{ enabled: boolean } | null>(null)
  const [voiceState, setVoiceState] = useState<VoiceState>('idle')
  const [transcript, setTranscript] = useState('')
  const [promotePath, setPromotePath] = useState<string | undefined>()
  const [snippet, setSnippet] = useState('')
  const recorderRef = useRef<MediaRecorder | null>(null)
  const chunksRef = useRef<Blob[]>([])
  const streamRef = useRef<MediaStream | null>(null)
  const mountedRef = useRef(true)
  const releaseRef = useRef(false)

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

  useEffect(() => {
    mountedRef.current = true
    void getAsrStatus()
      .then((status) => {
        if (mountedRef.current) {
          setAsrStatus({ enabled: status.enabled === true })
        }
      })
      .catch(() => {
        if (mountedRef.current) {
          setAsrStatus({ enabled: false })
        }
      })
    return () => {
      mountedRef.current = false
      const recorder = recorderRef.current
      if (recorder && recorder.state !== 'inactive') {
        recorder.onstop = null
        recorder.stop()
      }
      streamRef.current?.getTracks().forEach((track) => track.stop())
    }
  }, [])

  const view = panelView({ documents, memories, hits, query })
  const showVoice = voiceControlsVisible(asrStatus)

  async function finishRecording(blob: Blob) {
    setVoiceState((current) => transitionVoice(current, 'stop'))
    try {
      const audioBase64 = await blobToBase64(blob)
      const result = await transcribeVoice({
        audioBase64,
        filename: filenameForMime(blob.type),
        mimeType: blob.type || 'audio/webm',
        useGlossary: true,
      })
      if (!mountedRef.current) {
        return
      }
      setTranscript(result.text ?? '')
      setVoiceState((current) => transitionVoice(current, 'success'))
    } catch (caught) {
      if (!mountedRef.current) {
        return
      }
      setVoiceState((current) => transitionVoice(current, 'fail'))
      setError(caught instanceof Error ? caught.message : String(caught))
    }
  }

  async function beginRecording() {
    if (recorderRef.current && recorderRef.current.state === 'recording') {
      return
    }
    releaseRef.current = false
    setError(undefined)
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true })
      if (!mountedRef.current || releaseRef.current) {
        stream.getTracks().forEach((track) => track.stop())
        return
      }
      streamRef.current = stream
      const preferred = 'audio/webm;codecs=opus'
      const mimeType =
        typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported(preferred)
          ? preferred
          : typeof MediaRecorder !== 'undefined' && MediaRecorder.isTypeSupported('audio/webm')
            ? 'audio/webm'
            : ''
      const recorder = new MediaRecorder(stream, mimeType ? { mimeType } : undefined)
      chunksRef.current = []
      recorder.ondataavailable = (event) => {
        if (event.data.size > 0) {
          chunksRef.current.push(event.data)
        }
      }
      recorder.onstop = () => {
        const type = recorder.mimeType || mimeType || 'audio/webm'
        const blob = new Blob(chunksRef.current, { type })
        stream.getTracks().forEach((track) => track.stop())
        streamRef.current = null
        recorderRef.current = null
        void finishRecording(blob)
      }
      recorderRef.current = recorder
      recorder.start()
      setVoiceState((current) => transitionVoice(current, 'start'))
      if (releaseRef.current) {
        recorder.stop()
      }
    } catch (caught) {
      if (!mountedRef.current) {
        return
      }
      setVoiceState((current) => transitionVoice(current, 'fail'))
      setError(caught instanceof Error ? caught.message : String(caught))
    }
  }

  function endRecording() {
    releaseRef.current = true
    const recorder = recorderRef.current
    if (!recorder || recorder.state === 'inactive') {
      return
    }
    recorder.stop()
  }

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

  async function onCopyForChat() {
    const text = transcript
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(text)
      } catch {
        // Clipboard permission can fail; the chat event still carries the transcript.
      }
    }
    window.dispatchEvent(new CustomEvent('dsh-pkb:insert-chat', { detail: { text } }))
  }

  async function onSaveNote() {
    setBusy(true)
    setError(undefined)
    try {
      await ingestText(buildVoiceNotePayload(transcript, Date.now()))
      await reload()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setBusy(false)
    }
  }

  async function onSaveMemory() {
    setBusy(true)
    setError(undefined)
    try {
      await rememberText({ text: transcript.trim(), scope: 'project', source: 'voice' })
      await reload()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setBusy(false)
    }
  }

  async function onPromote(event: FormEvent, path: string) {
    event.preventDefault()
    const payload = buildPromotePayload(path, snippet)
    if (!payload.text) {
      return
    }
    setBusy(true)
    setError(undefined)
    try {
      await promoteToMemory(payload)
      setPromotePath(undefined)
      setSnippet('')
      await reload()
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setBusy(false)
    }
  }

  const transcriptReady = transcript.trim().length > 0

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
      {showVoice ? (
        <section aria-label="Push-to-Talk Voice">
          <h2>Push-to-Talk Voice</h2>
          <button
            type="button"
            disabled={busy || voiceState === 'transcribing'}
            onPointerDown={(event) => {
              event.preventDefault()
              void beginRecording()
            }}
            onPointerUp={() => endRecording()}
            onPointerCancel={() => endRecording()}
          >
            {voiceState === 'recording' ? 'Release to transcribe' : 'Push to talk'}
          </button>
          <p>{voiceState}</p>
          <label>
            Transcript
            <textarea
              aria-label="Voice transcript"
              value={transcript}
              onChange={(event) => setTranscript(event.target.value)}
              rows={3}
            />
          </label>
          <div>
            <button type="button" disabled={!transcriptReady} onClick={() => void onCopyForChat()}>
              Copy for Chat
            </button>
            <button type="button" disabled={busy || !transcriptReady} onClick={() => void onSaveNote()}>
              Save as Note
            </button>
            <button type="button" disabled={busy || !transcriptReady} onClick={() => void onSaveMemory()}>
              Save as Memory
            </button>
          </div>
        </section>
      ) : null}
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
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setPromotePath(doc.path)
                  setSnippet('')
                }}
              >
                Promote
              </button>
              {promotePath === doc.path ? (
                <form onSubmit={(event) => void onPromote(event, doc.path)}>
                  <input
                    aria-label={`Promote snippet for ${doc.path}`}
                    value={snippet}
                    onChange={(event) => setSnippet(event.target.value)}
                    placeholder="Snippet to remember"
                  />
                  <button type="submit" disabled={busy || snippet.trim().length === 0}>
                    Save snippet
                  </button>
                </form>
              ) : null}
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
