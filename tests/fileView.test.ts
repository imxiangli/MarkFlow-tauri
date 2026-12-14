import assert from 'node:assert/strict'
import { after, beforeEach, test } from 'node:test'
import { createServer } from 'vite'
import type { BackupEntry, SessionState } from '../src/shared/types.ts'
import { snapshotSession } from '../src/renderer/src/lib/session.ts'

// Exercise the real tab actions, including Vite's aliases and bundled guide imports.
const storage = Object.create({
  getItem(key: string) { return this[key] ?? null },
  setItem(key: string, value: string) { this[key] = value },
  removeItem(key: string) { delete this[key] }
})
Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true })
let session: SessionState
const recent: string[] = []
const mf = {
  readFile: async (path: string) => ({ path, binary: false, content: '# Title', mtime: 1 }),
  addRecent(path: string) { recent.push(path) },
  stat: async (path: string) => path === '/missing.md' ? null : { isDirectory: path === '/notes', isFile: path !== '/notes' },
  openWorkspace: async (path: string) => ({ path, type: 'dir', children: [] }),
  setSession: async (value: SessionState) => { session = structuredClone(value) },
  watchFiles() {},
  rename: async () => {},
  refreshWorkspace: async () => null,
  showSaveDialog: async () => '/saved.md',
  writeFile: async () => ({ mtime: 2 }),
  print: async () => true
}
Object.assign(globalThis, { window: { mf, setTimeout, matchMedia: () => ({ matches: false }) } })

const server = await createServer({
  server: { middlewareMode: true, hmr: false, watch: null },
  appType: 'custom',
  optimizeDeps: { noDiscovery: true }
})
after(() => server.close())
const actions = await server.ssrLoadModule('/src/renderer/src/actions.ts') as typeof import('../src/renderer/src/actions.ts')
const store = await server.ssrLoadModule('/src/renderer/src/store.ts') as typeof import('../src/renderer/src/store.ts')
const { activeViewMode, getState, setState, useStore } = store
beforeEach(() => {
  recent.length = 0
  for (const key of Object.keys(storage)) delete storage[key]
  setState(useStore.getInitialState())
})

test('a restart keeps tab order, active tab, views and empty documents without opening extra folders', async () => {
  const first = await actions.openFile('/one.md')
  assert.ok(first)
  actions.setViewMode('edit')
  actions.toggleViewMode()
  await actions.openFile('/two.md')
  const third = await actions.openFile('/three.md')
  assert.ok(third)
  actions.setViewMode('split')
  actions.newUntitled('', 'Untitled-5.sql', false, { kind: 'text', language: 'SQL' })
  actions.activate(first.id)
  await actions.closeTab(getState().tabs[1].id)
  await actions.persistSession()
  assert.deepEqual(session.files, ['/one.md', '/three.md'])
  setState(useStore.getInitialState())
  actions.applySettings({ ...getState().settings, openParentFolder: true })
  recent.length = 0
  await actions.restoreSession(session, [])
  assert.deepEqual(getState().tabs.map((tab) => tab.name), ['one.md', 'three.md', 'Untitled-5.sql'])
  assert.equal(store.activeTab()?.path, '/one.md')
  assert.equal(activeViewMode(), 'preview')
  actions.toggleViewMode()
  assert.equal(activeViewMode(), 'edit')
  assert.equal(getState().tabs[1].view.mode, 'split')
  assert.equal(getState().tabs[2].language, 'SQL')
  assert.equal(getState().root, null)
  assert.deepEqual(recent, [])
})

test('stashed drafts use backup IDs, keeping order, selection and active tab even with duplicate names', async () => {
  const draft = actions.newUntitled('first secret', 'Draft.md')
  actions.setViewMode('edit')
  await actions.openFile('/notes/file.md')
  const other = actions.newUntitled('second secret', 'Draft.md')
  actions.activate(draft.id)
  const ids = new Map([[draft.id, 'backup-1'], [other.id, 'backup-2']])
  const position = { anchor: 7, head: 3, top: 240 }
  const saved = snapshotSession(getState(), (id) => ids.get(id), () => position, new Map([[draft.id, 558]]))
  assert.ok(!JSON.stringify(saved).includes('secret'))
  const backups: BackupEntry[] = [other, draft].map((tab) => ({
    id: ids.get(tab.id)!, path: null, name: tab.name, kind: 'markdown', content: tab.content, savedHash: '', time: 1
  }))
  setState(useStore.getInitialState())
  const adopted = await actions.restoreSession(saved, backups)
  assert.equal(adopted.size, 2)
  assert.deepEqual(getState().tabs.map((tab) => tab.content), ['first secret', '# Title', 'second secret'])
  assert.equal(store.activeTab()?.content, 'first secret')
  assert.equal(activeViewMode(), 'edit')
  const { editorBridge } = await server.ssrLoadModule('/src/renderer/src/editor/bridge.ts')
  const { previewScrollPositions } = await server.ssrLoadModule('/src/renderer/src/lib/scrollSync.ts')
  assert.deepEqual(editorBridge.position(getState().activeId), position)
  assert.equal(previewScrollPositions.get(getState().activeId), 558)
  // A discarded draft leaves neither content nor an empty stand-in.
  await actions.restoreSession(saved, [])
  assert.deepEqual(getState().tabs.map((tab) => tab.name), ['file.md'])
})

test('legacy sessions skip missing paths and merge crash backups without changing focus', async () => {
  await actions.restoreSession({
    root: '/notes', files: ['/missing.md', '/notes/a.md', '/notes/b.md', '/notes/./a.md'], active: '/notes/a.md'
  }, [{
    id: 'backup-3', path: '/notes/b.md', name: 'b.md', kind: 'markdown', content: 'local', savedHash: 'older', time: 1
  }])
  assert.equal(getState().root, '/notes')
  assert.equal(getState().sidebarVisible, true)
  assert.deepEqual(getState().tabs.map((tab) => tab.path), ['/notes/a.md', '/notes/b.md'])
  assert.equal(store.activeTab()?.path, '/notes/a.md')
  assert.equal(getState().tabs[1].content, 'local')
  assert.equal(getState().tabs[1].externalChange, true)
})

test('file tree defaults to all files and each Markdown tab has an independent view', async () => {
  assert.equal(getState().settings.showAllFiles, true)
  assert.equal(getState().settings.showHiddenFiles, false)
  const first = await actions.openFile('/one/README.md')
  assert.ok(first)
  actions.setViewMode('split')
  const second = await actions.openFile('/two/README.md')
  assert.ok(second)
  assert.equal(activeViewMode(), 'preview')
  actions.runMenuCommand('view-edit')
  actions.activate(first.id)
  assert.equal(activeViewMode(), 'split')
  await actions.closeTab(first.id)
  assert.equal(activeViewMode(), 'edit')
  await actions.reopenClosedTab()
  assert.equal(activeViewMode(), 'split')
})

test('reopening restores the chosen view and toggle target independently of the default', async () => {
  await actions.openFile('C:/notes/a.md')
  actions.setViewMode('edit')
  actions.toggleViewMode()
  await actions.openFile('C:/notes/b.md')
  actions.setViewMode('split')
  setState(useStore.getInitialState())
  actions.applySettings({ ...getState().settings, viewMode: 'edit', restoreSession: false })
  await actions.openFile('c:\\NOTES\\A.md')
  assert.equal(activeViewMode(), 'preview')
  actions.toggleViewMode()
  assert.equal(activeViewMode(), 'edit')
  await actions.openFile('C:/notes/b.md')
  assert.equal(activeViewMode(), 'split')
  await actions.openFile('C:/notes/new.md')
  assert.equal(activeViewMode(), 'edit')
})

test('first save and folder renames preserve the selected mode', async () => {
  const tab = actions.newUntitled('hello')
  actions.setViewMode('edit')
  assert.equal(await actions.saveTab(tab.id, { quiet: true }), true)
  await actions.closeTab(tab.id)
  await actions.openFile('/saved.md')
  assert.equal(activeViewMode(), 'edit')
  await actions.openFile('/notes/doc.md')
  actions.setViewMode('split')
  await actions.closeActiveTab()
  await actions.renameEntry('/notes', 'drafts')
  await actions.openFile('/drafts/doc.md')
  assert.equal(activeViewMode(), 'split')
  await actions.openFile('/notes/doc.md')
  assert.equal(activeViewMode(), 'preview')
})

test('printing and switching to code files do not overwrite Markdown preferences', async () => {
  await actions.openFile('/a.md')
  actions.setViewMode('edit')
  const printing = actions.printDocument()
  assert.equal(activeViewMode(), 'preview')
  await actions.openFile('/b.md')
  actions.setViewMode('split')
  await printing
  assert.equal(activeViewMode(), 'split')
  await actions.openFile('/main.ts')
  actions.setViewMode('preview')
  assert.equal(activeViewMode(), 'edit')
  setState(useStore.getInitialState())
  await actions.openFile('/a.md')
  assert.equal(activeViewMode(), 'edit')
})
