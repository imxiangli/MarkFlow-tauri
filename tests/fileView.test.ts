import assert from 'node:assert/strict'
import { after, beforeEach, test } from 'node:test'
import { createServer } from 'vite'

// Exercise the real tab actions, including Vite's aliases and bundled guide imports.
const storage = Object.create({
  getItem(key: string) { return this[key] ?? null },
  setItem(key: string, value: string) { this[key] = value },
  removeItem(key: string) { delete this[key] }
})
Object.defineProperty(globalThis, 'localStorage', { value: storage, configurable: true })
const mf = {
  readFile: async (path: string) => ({ path, binary: false, content: '# Title', mtime: 1 }),
  addRecent() {},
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
  for (const key of Object.keys(storage)) delete storage[key]
  setState(useStore.getInitialState())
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
