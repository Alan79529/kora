export interface DocumentRow {
  path: string
  status: string
  hash?: string
  kind?: string
}

export interface MemoryRow {
  id: string
  text: string
  pinned: boolean
  scope?: string
}

export interface SearchHit {
  path: string
  score?: number
}

export interface PanelInput {
  documents: DocumentRow[]
  memories: MemoryRow[]
  hits: SearchHit[]
  query: string
}

export interface PanelView {
  empty: boolean
  emptyTitle: string
  emptyBody: string
  showUpload: boolean
  documents: DocumentRow[]
  memories: MemoryRow[]
  hits: SearchHit[]
}

export function panelView(input: PanelInput): PanelView {
  const empty = input.documents.length === 0 && input.memories.length === 0
  return {
    empty,
    emptyTitle: 'No knowledge or memories yet',
    emptyBody: empty
      ? 'Upload a Markdown or text file to start the knowledge vault. Pin memories from the list after they exist.'
      : '',
    showUpload: true,
    documents: input.documents,
    memories: input.memories,
    hits: input.hits,
  }
}

export type VoiceState = 'idle' | 'recording' | 'transcribing' | 'ready' | 'error'

export type VoiceEvent = 'start' | 'stop' | 'success' | 'fail' | 'reset'

export interface AsrVisibility {
  enabled?: boolean
}

export function voiceControlsVisible(asrStatus: AsrVisibility | null | undefined): boolean {
  return asrStatus?.enabled === true
}

export function transitionVoice(state: VoiceState, event: VoiceEvent): VoiceState {
  switch (event) {
    case 'start':
      return 'recording'
    case 'stop':
      return state === 'recording' ? 'transcribing' : state
    case 'success':
      return 'ready'
    case 'fail':
      return 'error'
    case 'reset':
      return 'idle'
    default:
      return state
  }
}

export interface VoiceNotePayload {
  name: string
  text: string
  kind: 'note'
}

export function buildVoiceNotePayload(transcript: string, timestamp: number): VoiceNotePayload {
  const stamp = new Date(timestamp).toISOString().replace(/[:.]/g, '-')
  return {
    name: `voice-${stamp}.md`,
    text: transcript.trim(),
    kind: 'note',
  }
}

export interface PromotePayload {
  path: string
  text: string
  scope: 'project'
}

export function buildPromotePayload(path: string, snippet: string): PromotePayload {
  return {
    path,
    text: snippet.trim(),
    scope: 'project',
  }
}
