import assert from 'node:assert/strict'
import { describe, it } from 'node:test'

import {
  buildPromotePayload,
  buildVoiceNotePayload,
  panelView,
  transitionVoice,
  voiceControlsVisible,
} from '../src/panel-state.ts'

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

describe('voice controls', () => {
  it('hides voice controls unless ASR is enabled', () => {
    assert.equal(voiceControlsVisible(undefined), false)
    assert.equal(voiceControlsVisible(null), false)
    assert.equal(voiceControlsVisible({}), false)
    assert.equal(voiceControlsVisible({ enabled: false }), false)
    assert.equal(voiceControlsVisible({ enabled: true }), true)
  })

  it('moves push-to-talk from idle through a transcript or an error', () => {
    assert.equal(transitionVoice('idle', 'start'), 'recording')
    assert.equal(transitionVoice('recording', 'stop'), 'transcribing')
    assert.equal(transitionVoice('transcribing', 'success'), 'ready')
    assert.equal(transitionVoice('transcribing', 'fail'), 'error')
    assert.equal(transitionVoice('error', 'reset'), 'idle')
    assert.equal(transitionVoice('idle', 'stop'), 'idle')
    assert.equal(transitionVoice('ready', 'start'), 'recording')
  })

  it('builds a note under notes and a project promote payload', () => {
    const note = buildVoiceNotePayload('  hello whisper  ', 0)
    assert.equal(note.kind, 'note')
    assert.equal(note.text, 'hello whisper')
    assert.equal(note.name, 'voice-1970-01-01T00-00-00-000Z.md')

    assert.deepEqual(buildPromotePayload('notes/a.md', '  snippet  '), {
      path: 'notes/a.md',
      text: 'snippet',
      scope: 'project',
    })
  })
})
