window.__ModuleLoader__.load({
  id: 'dsh-pkb',
  factory: function (require) {
    var module = { exports: {} }
    var exports = module.exports
    var React = require('react')

    var PREFIX = '/plugins/dsh-pkb'

    function json(path, init) {
      return fetch(PREFIX + path, Object.assign({ cache: 'no-store' }, init, {
        headers: Object.assign({ 'content-type': 'application/json' }, (init && init.headers) || {}),
      })).then(function (response) {
        return response.json().then(function (body) {
          if (!response.ok) {
            throw new Error((body && body.error) || ('PKB request failed: ' + response.status))
          }
          return body
        })
      })
    }

    function panelView(input) {
      var empty = input.documents.length === 0 && input.memories.length === 0
      return {
        empty: empty,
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

    function PkbPanel() {
      var documentsState = React.useState([])
      var documents = documentsState[0]
      var setDocuments = documentsState[1]
      var memoriesState = React.useState([])
      var memories = memoriesState[0]
      var setMemories = memoriesState[1]
      var hitsState = React.useState([])
      var hits = hitsState[0]
      var setHits = hitsState[1]
      var queryState = React.useState('')
      var query = queryState[0]
      var setQuery = queryState[1]
      var errorState = React.useState(undefined)
      var error = errorState[0]
      var setError = errorState[1]
      var busyState = React.useState(false)
      var busy = busyState[0]
      var setBusy = busyState[1]

      var reload = React.useCallback(function () {
        return Promise.all([json('/documents'), json('/memory')]).then(function (parts) {
          setDocuments((parts[0] && parts[0].documents) || [])
          setMemories((parts[1] && parts[1].memories) || [])
        })
      }, [])

      React.useEffect(function () {
        reload().catch(function (caught) {
          setError(caught instanceof Error ? caught.message : String(caught))
        })
      }, [reload])

      var view = panelView({ documents: documents, memories: memories, hits: hits, query: query })

      function onUpload(event) {
        var file = event.target.files && event.target.files[0]
        if (!file) return
        setBusy(true)
        setError(undefined)
        file.text().then(function (text) {
          return json('/ingest-text', {
            method: 'POST',
            body: JSON.stringify({ name: file.name, text: text, kind: 'note' }),
          })
        }).then(function () {
          return reload()
        }).catch(function (caught) {
          setError(caught instanceof Error ? caught.message : String(caught))
        }).then(function () {
          setBusy(false)
          event.target.value = ''
        })
      }

      function onPin(id, pinned) {
        setBusy(true)
        setError(undefined)
        json('/pin', { method: 'POST', body: JSON.stringify({ id: id, pinned: pinned }) })
          .then(function () { return reload() })
          .catch(function (caught) {
            setError(caught instanceof Error ? caught.message : String(caught))
          })
          .then(function () { setBusy(false) })
      }

      function onSearch(event) {
        event.preventDefault()
        setBusy(true)
        setError(undefined)
        json('/search', { method: 'POST', body: JSON.stringify({ query: query }) })
          .then(function (result) { setHits((result && result.hits) || []) })
          .catch(function (caught) {
            setError(caught instanceof Error ? caught.message : String(caught))
          })
          .then(function () { setBusy(false) })
      }

      return React.createElement(
        'section',
        { className: 'dsh-pkb-panel', 'aria-label': 'Personal knowledge base' },
        React.createElement('header', null,
          React.createElement('h1', null, 'PKB'),
          view.showUpload
            ? React.createElement('label', null, 'Upload',
              React.createElement('input', {
                type: 'file',
                accept: '.md,.txt,.markdown,text/plain',
                onChange: onUpload,
                disabled: busy,
              }))
            : null,
        ),
        error ? React.createElement('p', { role: 'alert' }, error) : null,
        view.empty
          ? React.createElement('div', { className: 'dsh-pkb-empty' },
            React.createElement('h2', null, view.emptyTitle),
            React.createElement('p', null, view.emptyBody))
          : null,
        React.createElement('form', { onSubmit: onSearch },
          React.createElement('input', {
            'aria-label': 'Search knowledge',
            value: query,
            onChange: function (event) { setQuery(event.target.value) },
            placeholder: 'Search knowledge',
          }),
          React.createElement('button', { type: 'submit', disabled: busy || query.trim().length === 0 }, 'Search'),
        ),
        hits.length > 0
          ? React.createElement('section', null,
            React.createElement('h2', null, 'Hits'),
            React.createElement('ul', null, hits.map(function (hit) {
              return React.createElement('li', { key: hit.path }, hit.path)
            })))
          : null,
        React.createElement('section', null,
          React.createElement('h2', null, 'Knowledge'),
          React.createElement('ul', null, view.documents.map(function (doc) {
            return React.createElement('li', { key: doc.path }, doc.path, ' ', React.createElement('small', null, doc.status))
          }))),
        React.createElement('section', null,
          React.createElement('h2', null, 'Memory'),
          React.createElement('ul', null, view.memories.map(function (memory) {
            return React.createElement('li', { key: memory.id },
              React.createElement('span', null, memory.text),
              React.createElement('button', {
                type: 'button',
                disabled: busy,
                onClick: function () { onPin(memory.id, !memory.pinned) },
              }, memory.pinned ? 'Unpin' : 'Pin'))
          }))),
      )
    }

    function PkbIcon() {
      return React.createElement('span', { 'data-dsh-panel-entry': 'dsh-pkb', 'aria-hidden': 'true' }, 'PKB')
    }

    function PkbPage() {
      return React.createElement('div', { className: 'dn_page' }, React.createElement(PkbPanel, null))
    }

    exports.name = 'dsh-pkb'
    exports.inject = ['slots']
    exports.apply = function apply(ctx) {
      ctx.slots.inject('sidebar.panellist', function () {
        return ctx.slots.register({
          name: 'sidebar.panellist',
          id: 'dsh-pkb',
          order: 70,
          label: function () { return 'PKB' },
        }, PkbIcon)
      })
      ctx.slots.inject('main', function () {
        return ctx.slots.register({
          name: 'main',
          key: 'dsh-pkb',
        }, PkbPage)
      })
    }

    return module.exports
  },
})
