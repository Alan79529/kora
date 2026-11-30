import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import { panelView } from '../src/panel-state.ts'

describe('panelView', () => {
  it('shows empty state and upload when there are no documents or memories', () => {
    const view = panelView({ documents: [], memories: [], hits: [], query: '' })
    assert.equal(view.empty, true)
    assert.equal(view.emptyTitle, 'No knowledge or memories yet')
    assert.equal(view.showUpload, true)
    assert.match(view.emptyBody, /upload/i)
  })

  it('hides empty state once a document exists', () => {
    const view = panelView({
      documents: [{ path: 'notes/a.md', status: 'indexed' }],
      memories: [],
      hits: [],
      query: '',
    })
    assert.equal(view.empty, false)
    assert.equal(view.showUpload, true)
  })
})
