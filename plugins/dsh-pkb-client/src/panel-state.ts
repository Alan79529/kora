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
