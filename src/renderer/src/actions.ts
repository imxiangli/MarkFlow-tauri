import { resolveLocale } from '@shared/i18n'
import { COMMAND_MAP } from '@shared/keybindings'
import { ENCODING_LABELS, extOf, isBinaryFile, isImageFile, isMarkdownFile } from '@shared/constants'
import type { BackupEntry, FileData, LineEnding, MenuCommand, ScanOptions, SessionState, Settings, TextEncoding, TreeNode, ViewMode, WriteResult } from '@shared/types'
import { EditorView } from '@codemirror/view'
import { redo, undo } from '@codemirror/commands'
import { editorBridge } from '@/editor/bridge'
import type { FormatCommand } from '@/editor/commands'
import { editorCommand } from '@/editor/keymap'
import { MARKDOWN_TYPE, documentType, languageAfterSave, nameForType } from '@/editor/languages'
import { detectContentType } from '@/editor/contentType'
import { bookmarkLines, gotoBookmark, openReplace, toggleBookmark, toggleSearchOption, seedFindFromSelection } from '@/editor/sublime'
import { jumpBack, jumpForward, recordJump, setLocationProvider, type NavLocation } from '@/lib/navHistory'
import { previewScrollPositions, previewTopLine } from '@/lib/scrollSync'
import { planSession, snapshotSession } from '@/lib/session'
import { LargeDecodeError, largeDocs, loadLargeDoc, saveLargeDoc } from '@/lib/largeFile'
import { backupIdFor, canStash, discardBackups, settleBackups, stashBackups } from '@/lib/backup'
import { hashString } from '@/lib/hash'
import { initialView, moveFileViews, rememberView, selectView } from '@/lib/fileView'
import { t } from '@/lib/i18n'
import { basename, dirname, fileUrlToPath, isInside, join, resolve, samePath } from '@/lib/path'
import { slugify } from '@/markdown/md'
import guideZh from '../../../docs/markdown-guide.zh-CN.md?raw'
import guideEn from '../../../docs/markdown-guide.en.md?raw'
import {
  activeTab,
  activeViewMode,
  getState,
  isDirty,
  isEditable,
  isNewDocument,
  setState,
  toast,
  updateTab,
  useStore,
  type Tab,
  type TabKind
} from '@/store'

const api = window.mf

let tabSeq = 0
const newId = (): string => `t${++tabSeq}`

function errMsg(e: unknown): string {
  const m = e instanceof Error ? e.message : String(e)
  // Strip Electron's "Error invoking remote method 'x': Error: " prefix.
  return m.replace(/^Error invoking remote method '[^']+': (?:Error: )?/, '')
}

/** Kind by file name; 'text' is provisional until the content is sniffed (it may be binary). */
export function kindForPath(path: string): TabKind {
  if (isMarkdownFile(path)) return 'markdown'
  if (isImageFile(path)) return 'image'
  if (isBinaryFile(path)) return 'binary'
  return 'text'
}

/** Tab fields that come from reading a file. */
function fromFile(data: FileData): Partial<Tab> {
  if (data.binary) return { mtime: data.mtime, size: data.size, tooLarge: data.tooLarge }
  // Large text streams in afterwards (startLargeLoad); the store never holds a copy of it.
  if ('large' in data) return { mtime: data.mtime, size: data.size, version: data.version, large: true, content: '', saved: '', dirty: false }
  return {
    content: data.content,
    saved: data.content,
    version: data.version,
    large: false,
    mtime: data.mtime,
    size: data.size,
    encoding: data.encoding,
    eol: data.eol,
    savedEol: data.eol
  }
}

function scanOptions(settings: Settings = getState().settings): ScanOptions {
  return { showAllFiles: settings.showAllFiles, showHiddenFiles: settings.showHiddenFiles }
}

export function syncWatchedFiles(): void {
  const files = getState().tabs.flatMap((tab) =>
    tab.path && isEditable(tab) ? [{ path: tab.path, stamp: tab.deleted ? undefined : tab.version?.stamp }] : []
  )
  api.watchFiles(files)
}

/* ------------------------------------------------------------------ */
/* Opening                                                             */
/* ------------------------------------------------------------------ */

export interface OpenOptions {
  line?: number
  column?: number
  length?: number
  anchor?: string
}

let revealSeq = 0
export function requestReveal(tabId: string, opts: OpenOptions): void {
  if (opts.line === undefined && !opts.anchor) return
  if (getState().activeId === tabId) recordJump()
  setState({ reveal: { tabId, line: opts.line, anchor: opts.anchor, seq: ++revealSeq, ...opts } })
}

export function activate(id: string): void {
  if (getState().activeId === id) return
  recordJump()
  setState({ activeId: id })
}

// Opened files go right after the active tab; a new blank file goes at the end.
function insertTab(tab: Tab, atEnd = false): void {
  const s = getState()
  const active = activeTab(s)
  const replaceable =
    active && !active.path && !active.builtin && active.content === '' && active.saved === '' ? active : null
  let tabs: Tab[]
  if (replaceable) {
    tabs = s.tabs.map((x) => (x.id === replaceable.id ? tab : x))
    editorBridge.drop(replaceable.id)
  } else {
    const idx = active && !atEnd ? s.tabs.indexOf(active) : s.tabs.length - 1
    tabs = [...s.tabs.slice(0, idx + 1), tab, ...s.tabs.slice(idx + 1)]
  }
  if (!replaceable) recordJump()
  setState({ tabs, activeId: tab.id })
}

async function readTab(path: string, encoding?: TextEncoding): Promise<Tab | null> {
  let kind = kindForPath(path)
  let data: FileData | null = null
  if (kind !== 'image') {
    try {
      data = await api.readFile(path, encoding)
    } catch (e) {
      toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
      return null
    }
    // Any file opens: text in the editor (whatever its extension), everything else in the binary view.
    kind = data.binary ? 'binary' : kind === 'binary' ? 'text' : kind
  }
  return {
    id: newId(),
    path,
    name: basename(path),
    kind,
    view: initialView(kind === 'markdown' ? path : null, getState().settings.viewMode),
    content: '',
    saved: '',
    mtime: 0,
    encodingExplicit: encoding !== undefined,
    encoding,
    externalChange: false,
    deleted: false,
    ...(data ? fromFile(data) : {})
  }
}

export async function openFile(path: string, opts: OpenOptions = {}): Promise<Tab | null> {
  const existing = getState().tabs.find((x) => samePath(x.path, path))
  if (existing) {
    activate(existing.id)
    requestReveal(existing.id, opts)
    return existing
  }
  const tab = await readTab(path)
  if (!tab) return null
  // It may have been opened while we were reading.
  const again = getState().tabs.find((x) => samePath(x.path, path))
  if (again) {
    activate(again.id)
    return again
  }
  insertTab(tab)
  if (tab.large) void startLargeLoad(tab.id, path)
  api.addRecent(path, 'file')
  syncWatchedFiles()
  const s = getState()
  if (!s.root && s.settings.openParentFolder) void openFolder(dirname(path), { quiet: true })
  requestReveal(tab.id, opts)
  return tab
}

/* ------------------------------------------------------------------ */
/* Large files                                                         */
/* ------------------------------------------------------------------ */

// Replay notifications received during a write or streaming read. Ignoring
// events for a fixed time after a save also hides real external changes.
const saving = new Set<string>()
const pendingChanges = new Set<string>()

function checkPendingChange(id: string): void {
  if (!pendingChanges.delete(id)) return
  const tab = getState().tabs.find((x) => x.id === id)
  if (tab?.path) void handleFileChanged(tab.path, 'change')
}

/**
 * Stream a large file into its tab (first open, reload, reopen with another encoding). The tab
 * shows a progress view meanwhile; closing it cancels the load.
 */
async function startLargeLoad(tabId: string, path: string, encoding?: TextEncoding): Promise<boolean> {
  updateTab(tabId, { loading: 0 })
  const alive = () => getState().tabs.some((x) => x.id === tabId)
  try {
    const result = await loadLargeDoc(path, encoding, (loading) => alive() && updateTab(tabId, { loading }), alive)
    if (!result || !alive()) return false
    largeDocs.set(tabId, result.doc)
    updateTab(tabId, {
      loading: undefined,
      version: result.version,
      large: true,
      content: '',
      saved: '',
      deleted: false,
      encoding: result.encoding,
      encodingExplicit: encoding !== undefined,
      eol: result.eol,
      savedEol: result.eol,
      dirty: false,
      externalChange: false
    })
    const tab = getState().tabs.find((x) => x.id === tabId)
    if (tab) editorBridge.resetTab(tab)
    return true
  } catch (e) {
    if (alive()) {
      if (e instanceof LargeDecodeError) {
        toast(t('toast.decodeFailed', { name: basename(path), encoding: ENCODING_LABELS[e.encoding] }), 'error')
      } else if (errMsg(e) === 'ECONFLICT') {
        toast(t('toast.changedWhileReading', { name: basename(path) }), 'error')
      } else {
        toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
      }
      // Nothing usable was loaded on a first open; a failed reload keeps the old text.
      if (editorBridge.getDoc(tabId) || largeDocs.has(tabId)) updateTab(tabId, { loading: undefined })
      else void closeTab(tabId, true)
    }
    return false
  } finally {
    checkPendingChange(tabId)
  }
}

/** The native router marks a folder as this window's before the page opens it. When the
 * page then gives up, release that claim, or later clicks on the folder find an owner
 * that shows nothing. */
async function releaseWorkspaceClaim(): Promise<void> {
  if (getState().root) return
  try {
    await api.closeWorkspace()
  } catch (e) {
    console.warn('[workspace]', e)
  }
}

export async function openFolder(root: string, opts: { quiet?: boolean } = {}): Promise<void> {
  try {
    const tree = await api.openWorkspace(root, scanOptions())
    setState((s) => ({
      root,
      tree,
      expanded: { [root]: true },
      sidebarVisible: opts.quiet ? s.sidebarVisible : true,
      sidebarPanel: opts.quiet ? s.sidebarPanel : 'files'
    }))
  } catch (e) {
    toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
    await releaseWorkspaceClaim()
  }
}

/** Another request for the folder this window owns: show it instead of reopening it. */
export async function revealFolder(path: string): Promise<void> {
  const { root } = getState()
  if (root && samePath(root, path)) {
    setState({ sidebarVisible: true, sidebarPanel: 'files' })
    return
  }
  // The native side thinks this window owns the folder but it never opened (or was closed).
  await openFolder(path)
}

export async function closeFolder(): Promise<void> {
  await api.closeWorkspace()
  setState({ root: null, tree: null, expanded: {} })
}

export async function openPaths(paths: string[]): Promise<void> {
  try {
    await api.forwardOpenPaths(paths)
  } catch (e) {
    toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
  }
}

/** Only consume paths already assigned to this window by the native router. */
export async function openPathsHere(paths: string[]): Promise<void> {
  const folders: string[] = []
  const files: string[] = []
  for (const p of paths) {
    const st = await api.stat(p)
    if (!st) toast(t('toast.openFailed', { msg: p }), 'error')
    else if (st.isDirectory) folders.push(p)
    else files.push(p)
  }
  // Open the folder first so files inside it show up highlighted in the tree.
  if (folders.length) await openFolder(folders[0])
  for (const f of files) await openFile(f)
}

export async function showOpenFile(): Promise<void> {
  const s = getState()
  const paths = await api.showOpenFile(s.root ?? undefined)
  if (paths?.length) await openPaths(paths)
}

export async function showOpenFolder(): Promise<void> {
  const p = await api.showOpenFolder()
  if (p) await openPaths([p])
}

let untitledSeq = 0
function untitledTab(
  content = '',
  name?: string,
  builtin = false,
  type: Pick<Tab, 'kind' | 'language' | 'autoType'> = { kind: 'markdown' }
): Tab {
  // Keep numbering past restored "Untitled-N" documents, whatever their type.
  const n = name ? /-(\d+)(?:\.[^.]*)?$/.exec(name) : null
  if (n) untitledSeq = Math.max(untitledSeq, Number(n[1]))
  return {
    id: newId(),
    path: null,
    name: name ?? `${t('common.untitled')}-${++untitledSeq}.md`,
    ...type,
    view: selectView(getState().settings.viewMode),
    content,
    saved: builtin ? content : '',
    mtime: 0,
    externalChange: false,
    deleted: false,
    builtin
  }
}

export function newUntitled(
  content = '',
  name?: string,
  builtin = false,
  type: Pick<Tab, 'kind' | 'language' | 'autoType'> = { kind: 'markdown' },
  atEnd = false
): Tab {
  const tab = untitledTab(content, name, builtin, type)
  insertTab(tab, atEnd)
  return tab
}

export function newFile(): void {
  // Starts as Markdown, but its type follows what's typed or pasted until one is chosen.
  const tab = newUntitled('', undefined, false, { kind: 'markdown', autoType: true }, true)
  if (tab.view.mode === 'preview') setViewMode(tab.view.lastEditMode)
  setTimeout(() => editorBridge.focus(), 50)
}

export function openGuide(): void {
  const locale = getState().locale
  const name = `${t('guide.title')}.md`
  const existing = getState().tabs.find((x) => x.builtin && x.name === name)
  if (existing) {
    activate(existing.id)
    return
  }
  newUntitled(locale === 'zh-CN' ? guideZh : guideEn, name, true)
}

/* ------------------------------------------------------------------ */
/* Saving / closing                                                    */
/* ------------------------------------------------------------------ */

export function updateContent(id: string, content: string): void {
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab || tab.content === content) return
  updateTab(id, { content })
  scheduleAutoSave(id)
  if (tab.autoType) scheduleTypeDetection(id)
}

const autoSaveTimers = new Map<string, number>()
function scheduleAutoSave(id: string): void {
  const s = getState()
  if (!s.settings.autoSave) return
  const tab = s.tabs.find((x) => x.id === id)
  if (!tab?.path) return
  clearTimeout(autoSaveTimers.get(id))
  autoSaveTimers.set(
    id,
    window.setTimeout(() => {
      autoSaveTimers.delete(id)
      const cur = getState().tabs.find((x) => x.id === id)
      if (getState().settings.autoSave && cur && isDirty(cur) && !cur.externalChange && !cur.deleted) {
        void saveTab(id, { quiet: true, auto: true })
      }
    }, 1000)
  )
}

export async function saveTab(id: string, opts: { saveAs?: boolean; quiet?: boolean; auto?: boolean; encoding?: TextEncoding } = {}): Promise<boolean> {
  flushPendingEdits()
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab || !isEditable(tab) || tab.loading !== undefined || saving.has(id)) return false
  if (opts.auto && (!tab.path || tab.externalChange || tab.deleted)) return false
  // Large files are written line by line from the editor's document, never as one string.
  const doc = tab.large ? (editorBridge.getDoc(id) ?? largeDocs.get(id) ?? null) : null
  if (tab.large && !doc) return false
  const content = tab.large ? '' : (editorBridge.getContent(id) ?? tab.content)
  const pendingAutoSave = autoSaveTimers.get(id)
  let path = tab.path
  if (!path || opts.saveAs) {
    const s = getState()
    const base = path ? dirname(path) : (s.root ?? s.homeDir)
    // Code / text files: offer their own extension, so Windows doesn't append ".md".
    const ext = tab.kind === 'text' ? extOf(tab.name) : ''
    const filters =
      tab.kind === 'text'
        ? [...(ext ? [{ name: ext.toUpperCase(), extensions: [ext] }] : []), { name: t('dialog.allFiles'), extensions: ['*'] }]
        : undefined
    const chosen = await api.showSaveDialog(join(base, tab.name), filters)
    if (!chosen) return false
    path = chosen
  }
  let encoding = opts.encoding ?? tab.encoding ?? 'utf8'
  const eol = tab.eol ?? 'lf'
  const target = path
  const changedPath = !samePath(target, tab.path)
  if (!changedPath && (tab.externalChange || tab.deleted)) {
    const choice = await api.showMessageBox({
      type: 'warning',
      message: t(tab.deleted ? 'confirm.recreate' : 'confirm.overwrite', { name: tab.name }),
      detail: t('confirm.saveCopyDetail'),
      buttons: [t(tab.deleted ? 'common.recreate' : 'common.overwrite'), t('menu.saveAs'), t('common.cancel')],
      defaultId: 1,
      cancelId: 2
    })
    if (choice === 1) return saveTab(id, { ...opts, saveAs: true })
    if (choice !== 0) return false
  }
  // Authorize only the disk version the user saw. A deleted file may only
  // be recreated if nothing else has appeared at its path in the meantime.
  const expectedVersion = changedPath ? undefined : tab.deleted ? null : tab.version
  if (!changedPath && expectedVersion === undefined) return false
  const write = (enc: TextEncoding) => {
    const options = { encoding: enc, eol, expectedVersion }
    return doc ? saveLargeDoc(doc, target, options) : api.writeFile(target, content, options)
  }
  saving.add(id)
  try {
    let result: WriteResult
    try {
      result = await write(encoding)
    } catch (e) {
      // A legacy encoding may silently change characters even when it accepts them.
      if (!errMsg(e).startsWith('EENCODE')) throw e
      const r = await api.showMessageBox({
        type: 'warning',
        message: t('confirm.encodeFailed', { name: basename(path), encoding: ENCODING_LABELS[encoding] }),
        detail: t('confirm.encodeFailedDetail'),
        buttons: [t('confirm.saveAsUtf8'), t('common.cancel')],
        defaultId: 0,
        cancelId: 1
      })
      if (r !== 0) {
        // Don't prompt again for the same edit. A newer edit has its own timer.
        if (pendingAutoSave !== undefined && autoSaveTimers.get(id) === pendingAutoSave) {
          clearTimeout(pendingAutoSave)
          autoSaveTimers.delete(id)
        }
        return false
      }
      encoding = 'utf8'
      result = await write(encoding)
    }
    const kind = isMarkdownFile(path) ? 'markdown' : 'text'
    updateTab(id, {
      path,
      name: basename(path),
      kind,
      // A new document's file name now decides what it is.
      ...(tab.path ? {} : { language: kind === 'markdown' ? undefined : languageAfterSave(tab.language, basename(path)) }),
      ...(doc
        ? // Edits made while writing keep the tab modified.
          { dirty: editorBridge.getDoc(id) !== doc }
        : { saved: content }),
      encoding,
      encodingExplicit: opts.encoding !== undefined || tab.encodingExplicit,
      eol,
      savedEol: eol,
      ...result,
      externalChange: false,
      deleted: false,
      builtin: false
    })
    if (changedPath) api.addRecent(path, 'file')
    syncWatchedFiles()
    // Do not let a close/quit discard edits made while saving.
    const current = getState().tabs.find((x) => x.id === id)
    if (changedPath && current?.kind === 'markdown' && !current.large) rememberView(path, current.view)
    if (current && isDirty(current)) return false
    if (!opts.quiet) toast(t('toast.saved', { name: basename(path) }), 'success', 1600)
    return true
  } catch (e) {
    const message = errMsg(e)
    if (message === 'ECONFLICT' || message === 'EDELETED') {
      // The save overtook the native watcher. Stop this save (including
      // Save All and quit) and let the user resolve the conflict.
      updateTab(id, { externalChange: message === 'ECONFLICT', deleted: message === 'EDELETED' })
      pendingChanges.add(id)
      if (!opts.auto) activate(id)
      return false
    }
    toast(t('toast.saveFailed', { msg: message }), 'error')
    return false
  } finally {
    saving.delete(id)
    checkPendingChange(id)
  }
}

export async function saveActive(saveAs = false): Promise<void> {
  const tab = activeTab()
  if (tab) await saveTab(tab.id, { saveAs })
}

export async function saveAll(): Promise<boolean> {
  for (const tab of getState().tabs.filter(isDirty)) {
    if (!(await saveTab(tab.id, { quiet: true }))) return false
  }
  return true
}

/** `stash` adds "Keep for Next Time" (closing a window, when every unsaved tab is backed up). */
async function confirmSave(names: string[], stash = false): Promise<'save' | 'stash' | 'discard' | 'cancel'> {
  const answers = stash ? (['save', 'stash', 'discard', 'cancel'] as const) : (['save', 'discard', 'cancel'] as const)
  const labels = { save: names.length === 1 ? t('common.save') : t('common.saveAll'), stash: t('common.stash'), discard: t('common.dontSave'), cancel: t('common.cancel') }
  const r = await api.showMessageBox({
    type: 'warning',
    message: names.length === 1 ? t('confirm.saveChanges', { name: names[0] }) : t('confirm.saveMany', { n: names.length }),
    detail: t(stash ? 'confirm.stashDetail' : 'confirm.saveChangesDetail'),
    buttons: answers.map((a) => labels[a]),
    defaultId: 0,
    cancelId: answers.length - 1
  })
  return answers[r] ?? 'cancel'
}

export async function closeTab(id: string, force = false): Promise<boolean> {
  flushPendingEdits()
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab) return true
  if (!force && isDirty(tab) && !tab.builtin) {
    const answer = await confirmSave([tab.name])
    if (answer === 'cancel') return false
    if (answer === 'save' && !(await saveTab(id))) return false
  }
  setState((s) => {
    const idx = s.tabs.findIndex((x) => x.id === id)
    const tabs = s.tabs.filter((x) => x.id !== id)
    let activeId = s.activeId
    if (activeId === id) activeId = tabs[Math.min(idx, tabs.length - 1)]?.id ?? null
    const closedPaths = tab.path ? [...s.closedPaths.filter((p) => p !== tab.path), tab.path].slice(-20) : s.closedPaths
    return { tabs, activeId, closedPaths }
  })
  editorBridge.drop(id)
  largeDocs.delete(id)
  syncWatchedFiles()
  return true
}

export async function closeTabs(ids: string[]): Promise<void> {
  for (const id of ids) if (!(await closeTab(id))) return
}

export async function closeActiveTab(): Promise<void> {
  const tab = activeTab()
  if (tab) await closeTab(tab.id)
  else await handleBeforeClose()
}

export async function reopenClosedTab(): Promise<void> {
  const s = getState()
  const path = s.closedPaths[s.closedPaths.length - 1]
  if (!path) return
  setState({ closedPaths: s.closedPaths.slice(0, -1) })
  await openFile(path)
}

export function cycleTab(delta: number): void {
  const s = getState()
  if (s.tabs.length < 2) return
  const idx = s.tabs.findIndex((x) => x.id === s.activeId)
  const next = s.tabs[(idx + delta + s.tabs.length) % s.tabs.length]
  activate(next.id)
}

let closing = false

export function idleForUpdate(): boolean {
  const s = getState()
  return s.ready && !closing && !saving.size && !checking.size && !blockEditFlush &&
    !exportingPdf && !exportingHtml && !s.forceLight &&
    !s.tabs.some((tab) => tab.loading !== undefined || isDirty(tab))
}

export async function handleBeforeClose(): Promise<void> {
  if (closing) return
  closing = true
  try {
    if (await prepareClose()) {
      await api.closeWindow()
      return
    }
  } catch (error) {
    toast(t('toast.saveFailed', { msg: errMsg(error) }), 'error')
  }
  closing = false
  api.closeCancelled()
}

async function prepareClose(): Promise<boolean> {
  flushPendingEdits()
  const dirty = getState().tabs.filter((x) => isDirty(x) && !x.builtin)
  if (dirty.length) {
    const answer = await confirmSave(
      dirty.map((x) => x.name),
      dirty.every(canStash)
    )
    if (answer === 'cancel') return false
    if (answer === 'stash') {
      // Kept on disk as backups: the next window / launch reopens them unsaved.
      await stashBackups()
    } else if (answer === 'save') {
      for (const tab of dirty) {
        if (!(await saveTab(tab.id, { quiet: true }))) return false
      }
    } else {
      // Deliberately discarded: do not offer these edits again on the next launch.
      await discardBackups()
    }
  }
  clearTimeout(sessionTimer)
  await persistSession()
  await settleBackups()
  return true
}

/** Build the tab strip once, without activating intermediate files, changing
 * recent-file order or opening a parent folder that the user had closed. */
export async function restoreSession(session: SessionState | null, backups: BackupEntry[]) {
  // The native side reserved this folder for the window. Scan it while the tabs are
  // rebuilt, and give the claim back when it is gone (deleted, unmounted volume).
  const folderOpened = session?.root
    ? (async () => {
        if ((await api.stat(session.root!))?.isDirectory) await openFolder(session.root!, { quiet: true })
        else await releaseWorkspaceClaim()
      })()
    : null
  const adopted = new Map<string, { backupId: string; content: string; path: string | null }>()
  const tabs: Tab[] = []
  let activeId: string | null = null
  for (const { tab: saved, backup, active } of planSession(session, backups)) {
    let tab: Tab | null = null
    const path = saved.path
    if (path && (await api.stat(path))?.isFile) {
      tab = await readTab(path, saved.encoding)
      if (!tab && saved.encoding) tab = await readTab(path)
    }
    if (backup) {
      if (tab && isEditable(tab) && !tab.large) {
        // Never silently overwrite a version written outside MarkFlow.
        tab.externalChange = hashString(tab.saved) !== backup.savedHash && tab.saved !== backup.content
        tab.content = backup.content
        tab.eol = backup.eol ?? tab.eol
      } else {
        // Missing files keep their save path. If the file became binary or
        // too large, keep its draft separate so it can be saved elsewhere.
        if (tab) tabs.push(tab)
        const missing = path && !tab
        tab = untitledTab(backup.content, backup.name, false, { kind: backup.kind, autoType: saved.untitled?.autoType })
        tab.encoding = backup.encoding
        tab.eol = backup.eol
        if (missing) {
          tab.path = path
          tab.deleted = true
        }
      }
      tab.language = backup.language
      adopted.set(tab.id, { backupId: backup.id, content: backup.content, path: backup.path })
    } else if (saved.guide) {
      tab = untitledTab(getState().locale === 'zh-CN' ? guideZh : guideEn, `${t('guide.title')}.md`, true)
    } else if (saved.untitled) {
      const { name, kind, autoType } = saved.untitled
      tab = untitledTab('', name, false, { kind, autoType })
    }
    if (!tab) continue
    if (saved.view && ['edit', 'split', 'preview'].includes(saved.view.mode)) {
      tab.view = selectView(saved.view.mode, saved.view)
    }
    if (!backup) tab.language = saved.language
    editorBridge.restorePosition(tab.id, saved.editor)
    if (saved.previewTop) previewScrollPositions.set(tab.id, saved.previewTop)
    tabs.push(tab)
    if (active) activeId = tab.id
  }
  await folderOpened
  setState({
    tabs,
    activeId: activeId ?? tabs.at(-1)?.id ?? null,
    sidebarVisible: session?.sidebarVisible ?? !!getState().root
  })
  for (const tab of tabs) {
    if (tab.large && tab.path) void startLargeLoad(tab.id, tab.path, tab.encodingExplicit ? tab.encoding : undefined)
  }
  if (adopted.size) toast(t('toast.restored', { n: adopted.size }), 'success', 6000)
  syncWatchedFiles()
  return adopted
}

/* ------------------------------------------------------------------ */
/* External changes                                                    */
/* ------------------------------------------------------------------ */

const checking = new Set<string>()

export async function handleFileChanged(path: string, kind: 'change' | 'unlink'): Promise<void> {
  const tab = getState().tabs.find((x) => samePath(x.path, path))
  if (!tab || !isEditable(tab)) return
  const { id } = tab
  if (saving.has(id) || checking.has(id) || tab.loading !== undefined) {
    pendingChanges.add(id)
    return
  }
  checking.add(id)
  try {
    // A rename-based save can already have recreated an unlinked file.
    const data = kind === 'unlink' && !(await api.stat(path)) ? null : await api.readFile(path, tab.encoding)
    const current = getState().tabs.find((x) => x.id === id)
    if (!current || !samePath(current.path, path)) return
    if (saving.has(id) || current.loading !== undefined || current.version !== tab.version) {
      pendingChanges.add(id)
      return
    }
    if (!data) {
      updateTab(id, { deleted: true, externalChange: false })
      return
    }
    if (data.binary) {
      updateTab(id, { externalChange: true, deleted: false })
      return
    }
    if (!current.deleted && data.version.stamp === current.version?.stamp && data.version.hash === current.version.hash) return
    // Inline preview edits are not in the tab store until committed.
    if (activeTab()?.id === id) flushPendingEdits()
    const cur = getState().tabs.find((x) => x.id === id)
    if (!cur) return
    if (isDirty(cur) || cur.externalChange) {
      updateTab(id, { version: data.version, externalChange: true, deleted: false })
      // A save can observe a file reappearing and disappearing again between
      // two watcher checks. Align its baseline with the version now displayed.
      syncWatchedFiles()
    } else {
      await applyDiskContents(cur, data)
    }
  } catch {
    const current = getState().tabs.find((x) => x.id === id)
    if (current && current.version === tab.version && samePath(current.path, path) && !(await api.stat(path))) {
      updateTab(id, { deleted: true, externalChange: false })
    }
  } finally {
    checking.delete(id)
    checkPendingChange(id)
  }
}

async function applyDiskContents(tab: Tab, data: Exclude<FileData, { binary: true }>): Promise<void> {
  if ('large' in data) {
    if (await startLargeLoad(tab.id, data.path, tab.encodingExplicit ? tab.encoding : undefined)) {
      updateTab(tab.id, { size: data.size, mtime: data.mtime })
    }
    return
  }
  if (!tab.large) editorBridge.setContent(tab.id, data.content)
  updateTab(tab.id, { ...fromFile(data), deleted: false, externalChange: false })
  if (tab.large) {
    largeDocs.delete(tab.id)
    editorBridge.resetTab(getState().tabs.find((x) => x.id === tab.id)!)
  }
}

export async function reloadTab(id: string): Promise<void> {
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab?.path || saving.has(id) || tab.loading !== undefined) return
  try {
    const data = await api.readFile(tab.path, tab.encoding)
    if (!data.binary && getState().tabs.find((x) => x.id === id) === tab) await applyDiskContents(tab, data)
  } catch (e) {
    toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
  }
}

/* ------------------------------------------------------------------ */
/* Encoding, line endings, syntax                                      */
/* ------------------------------------------------------------------ */

/** Re-read the file decoding it as `encoding` (for files whose encoding was guessed wrong). */
export async function reopenWithEncoding(id: string, encoding: TextEncoding): Promise<void> {
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab?.path || !isEditable(tab) || tab.loading !== undefined || saving.has(id)) return
  if (isDirty(tab)) {
    const r = await api.showMessageBox({
      type: 'warning',
      message: t('confirm.reopenDiscard', { name: tab.name }),
      buttons: [t('confirm.reopen'), t('common.cancel')],
      defaultId: 1,
      cancelId: 1
    })
    if (r !== 0) return
  }
  if (tab.large) {
    void startLargeLoad(id, tab.path, encoding)
    return
  }
  try {
    const data = await api.readFile(tab.path, encoding)
    if (data.binary) return
    if ('large' in data) {
      updateTab(id, { ...fromFile(data) })
      void startLargeLoad(id, tab.path, encoding)
      return
    }
    editorBridge.setContent(id, data.content, 'reopen')
    updateTab(id, { ...fromFile(data), encodingExplicit: true, externalChange: false })
  } catch (e) {
    toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
  }
}

/** Show a file the binary view rejected as text anyway (decoded as UTF-8). */
export async function openAsText(id: string): Promise<void> {
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab?.path) return
  try {
    const data = await api.readFile(tab.path, 'utf8')
    if (data.binary) return
    updateTab(id, { ...fromFile(data), encodingExplicit: true, kind: isMarkdownFile(tab.path) ? 'markdown' : 'text' })
    if ('large' in data) void startLargeLoad(id, tab.path, 'utf8')
  } catch (e) {
    toast(t('toast.openFailed', { msg: errMsg(e) }), 'error')
  }
}

/** Save the document in another encoding (e.g. convert GB18030 to UTF-8). */
export async function saveWithEncoding(id: string, encoding: TextEncoding): Promise<void> {
  await saveTab(id, { encoding })
}

/** Switch LF / CRLF; takes effect (and marks the document modified) until the next save. */
export function setLineEnding(id: string, eol: LineEnding): void {
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab || !isEditable(tab) || (tab.eol ?? 'lf') === eol) return
  updateTab(id, { eol, savedEol: tab.savedEol ?? tab.eol ?? 'lf' })
}

/** Choose the syntax of a text tab ('plain', a language name, or undefined to detect it again). */
export function setTabLanguage(id: string, language: string | undefined): void {
  updateTab(id, { language })
}

/**
 * Choose what a new document is (PLAIN_TEXT, MARKDOWN_TYPE or a syntax name). The text and its
 * undo history stay; the tab name, syntax and the file the save dialog offers follow.
 */
export function setDocumentType(id: string, type: string): void {
  flushPendingEdits()
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab || !isNewDocument(tab)) return
  // A type picked by hand stays, whatever is typed next.
  applyDocumentType(tab, type, { autoType: false })
  setTimeout(() => editorBridge.focus(), 50)
}

/** Let a new document's type follow its content again (and detect it now). */
export function setDocumentTypeAuto(id: string): void {
  flushPendingEdits()
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab || !isNewDocument(tab)) return
  updateTab(id, { autoType: true })
  detectDocumentType(id)
  setTimeout(() => editorBridge.focus(), 50)
}

function applyDocumentType(tab: Tab, type: string, extra: Partial<Tab> = {}): void {
  const markdown = type === MARKDOWN_TYPE
  updateTab(tab.id, {
    name: nameForType(tab.name, type),
    kind: markdown ? 'markdown' : 'text',
    // Type detection can finish after another tab has been activated.
    view: markdown ? selectView(tab.view.lastEditMode) : tab.view,
    language: markdown ? undefined : type,
    ...extra
  })
}

/** Waits for a pause in typing so the type doesn't flicker while a word is half written. */
const TYPE_DETECT_DELAY = 400
const typeDetectTimers = new Map<string, number>()
function scheduleTypeDetection(id: string): void {
  clearTimeout(typeDetectTimers.get(id))
  typeDetectTimers.set(
    id,
    window.setTimeout(() => {
      typeDetectTimers.delete(id)
      detectDocumentType(id)
    }, TYPE_DETECT_DELAY)
  )
}

/** Give an auto-typed new document the type its text looks like (Markdown for prose). */
function detectDocumentType(id: string): void {
  const tab = getState().tabs.find((x) => x.id === id)
  if (!tab?.autoType || !isNewDocument(tab) || tab.large) return
  const type = detectContentType(tab.content) ?? MARKDOWN_TYPE
  if (type === documentType(tab, tab.content)) return
  const hadFocus = tab.id === getState().activeId && !!editorBridge.view?.hasFocus
  applyDocumentType(tab, type)
  // Switching between Markdown and code re-attaches the editor; keep typing where you were.
  if (hadFocus) setTimeout(() => editorBridge.focus(), 0)
}

/* ------------------------------------------------------------------ */
/* File tree operations                                                */
/* ------------------------------------------------------------------ */

export async function refreshTree(): Promise<void> {
  const tree = await api.refreshWorkspace(scanOptions())
  if (tree && tree.path === getState().root) setState({ tree })
}

export function toggleExpanded(path: string, value?: boolean): void {
  setState((s) => ({ expanded: { ...s.expanded, [path]: value ?? !s.expanded[path] } }))
}

export function expandTo(path: string): void {
  const s = getState()
  if (!s.root || !isInside(path, s.root)) return
  const expanded = { ...s.expanded }
  let dir = dirname(path)
  while (isInside(dir, s.root)) {
    expanded[dir] = true
    const parent = dirname(dir)
    if (parent === dir) break
    dir = parent
  }
  setState({ expanded })
}

export async function createEntry(dir: string, name: string, type: 'file' | 'dir'): Promise<void> {
  let finalName = name.trim()
  if (!finalName) return
  if (type === 'file' && !/\.[^./\\]+$/.test(finalName)) finalName += '.md'
  const path = join(dir, finalName)
  try {
    if (type === 'file') await api.createFile(path, '')
    else await api.createDir(path)
  } catch (e) {
    const msg = errMsg(e)
    toast(/EEXIST/.test(msg) ? t('toast.nameExists', { name: finalName }) : t('toast.createFailed', { msg }), 'error')
    return
  }
  toggleExpanded(dir, true)
  await refreshTree()
  if (type === 'file') {
    const tab = await openFile(path)
    if (!tab || tab.id !== getState().activeId) return
    if (tab.kind === 'markdown' && tab.view.mode === 'preview') setViewMode(tab.view.lastEditMode)
    setTimeout(() => editorBridge.focus(), 80)
  }
}

export async function renameEntry(path: string, newName: string): Promise<void> {
  const name = newName.trim()
  if (!name || name === basename(path)) return
  const target = join(dirname(path), name)
  try {
    await api.rename(path, target)
  } catch (e) {
    const msg = errMsg(e)
    toast(/EEXIST/.test(msg) ? t('toast.nameExists', { name }) : t('toast.renameFailed', { msg }), 'error')
    return
  }
  moveFileViews(path, target)
  setState((s) => ({
    tabs: s.tabs.map((tab) => {
      if (!tab.path || !isInside(tab.path, path)) return tab
      const p = target + tab.path.slice(path.length)
      return { ...tab, path: p, name: basename(p) }
    }),
    expanded: Object.fromEntries(
      Object.entries(s.expanded).map(([k, v]) => [isInside(k, path) ? target + k.slice(path.length) : k, v])
    )
  }))
  syncWatchedFiles()
  await refreshTree()
}

export async function deleteEntry(path: string): Promise<void> {
  const r = await api.showMessageBox({
    type: 'warning',
    message: t('confirm.delete', { name: basename(path) }),
    detail: t('confirm.deleteDetail'),
    buttons: [t('common.delete'), t('common.cancel')],
    defaultId: 0,
    cancelId: 1
  })
  if (r !== 0) return
  try {
    await api.trash(path)
  } catch (e) {
    toast(errMsg(e), 'error')
    return
  }
  moveFileViews(path, null)
  for (const tab of getState().tabs.filter((x) => x.path && isInside(x.path, path))) {
    if (isDirty(tab)) updateTab(tab.id, { deleted: true })
    else await closeTab(tab.id, true)
  }
  await refreshTree()
}

export function flattenTree(node: TreeNode | null, out: TreeNode[] = []): TreeNode[] {
  if (!node) return out
  if (node.type === 'file') out.push(node)
  node.children?.forEach((c) => flattenTree(c, out))
  return out
}

/* ------------------------------------------------------------------ */
/* Links                                                               */
/* ------------------------------------------------------------------ */

export async function openWikilink(target: string): Promise<void> {
  const s = getState()
  const [rawName, heading] = target.split('#')
  const name = rawName.trim()
  const anchor = heading ? slugify(heading) : undefined
  const current = activeTab(s)
  if (!name) {
    if (anchor && current) requestReveal(current.id, { anchor })
    return
  }
  const lower = name.toLowerCase().replace(/\\/g, '/')
  const baseDir = current?.path ? dirname(current.path) : s.root
  // 1. relative to the current document
  if (baseDir) {
    for (const candidate of [name, `${name}.md`, `${name}.markdown`]) {
      const p = resolve(baseDir, candidate)
      const st = await api.stat(p)
      if (st?.isFile) {
        await openFile(p, { anchor })
        return
      }
    }
  }
  // 2. anywhere in the workspace, by file name
  const files = flattenTree(s.tree)
  const match =
    files.find((f) => basename(f.name).replace(/\.(md|markdown|mdx?)$/i, '').toLowerCase() === lower) ??
    files.find((f) => f.path.replace(/\\/g, '/').toLowerCase().endsWith('/' + lower + '.md')) ??
    files.find((f) => f.name.toLowerCase() === lower)
  if (match) {
    await openFile(match.path, { anchor })
    return
  }
  toast(t('toast.wikilinkNotFound', { name }), 'error')
}

export async function followLink(href: string): Promise<void> {
  const s = getState()
  const tab = activeTab(s)
  if (/^(https?|mailto):/i.test(href)) {
    await api.openExternal(href)
    return
  }
  if (href.startsWith('#')) {
    if (tab) requestReveal(tab.id, { anchor: decodeURIComponent(href.slice(1)) })
    return
  }
  if (/^[a-z][a-z0-9+.-]*:/i.test(href) && !/^[a-zA-Z]:[\\/]/.test(href) && !/^file:/i.test(href)) return
  const hashIdx = href.indexOf('#')
  const rawPath = hashIdx >= 0 ? href.slice(0, hashIdx) : href
  const anchor = hashIdx >= 0 ? decodeURIComponent(href.slice(hashIdx + 1)) : undefined
  let path = rawPath.replace(/\?.*$/, '')
  try {
    path = decodeURI(path)
  } catch {
    /* keep */
  }
  if (/^file:/i.test(path)) path = fileUrlToPath(path)
  const baseDir = tab?.path ? dirname(tab.path) : s.root
  if (!baseDir && !/^([a-zA-Z]:)?[\\/]/.test(path)) return
  const abs = resolve(baseDir ?? '/', path)
  const st = await api.stat(abs)
  if (!st) {
    // Allow extension-less links to Markdown files: [x](notes/page)
    const md = await api.stat(abs + '.md')
    if (md?.isFile) await openFile(abs + '.md', { anchor })
    else toast(t('toast.openFailed', { msg: abs }), 'error')
    return
  }
  if (st.isDirectory) {
    await openFolder(abs)
    return
  }
  await openFile(abs, { anchor })
}

/* ------------------------------------------------------------------ */
/* View / settings                                                     */
/* ------------------------------------------------------------------ */

export function setViewMode(mode: ViewMode): void {
  const tab = activeTab()
  if (tab?.kind !== 'markdown') return
  if (tab.large) {
    if (mode !== 'edit') toast(t('large.noPreview'))
    return
  }
  const view = selectView(mode, tab.view)
  updateTab(tab.id, { view })
  if (tab.path) rememberView(tab.path, view)
}

export function toggleViewMode(): void {
  const tab = activeTab()
  if (tab) setViewMode(tab.view.mode === 'preview' ? tab.view.lastEditMode : 'preview')
}

export async function updateSettings(partial: Partial<Settings>): Promise<void> {
  applySettings({ ...getState().settings, ...partial })
  const next = await api.setSettings(partial)
  applySettings(next)
}

export function applySettings(settings: Settings): void {
  const prev = getState().settings
  setState((s) => ({ settings, locale: resolveLocale(settings.language, s.systemLocale) }))
  if (prev.showAllFiles !== settings.showAllFiles || prev.showHiddenFiles !== settings.showHiddenFiles) {
    void refreshTree()
  }
}

export function toggleSidebar(panel?: 'files' | 'outline' | 'search'): void {
  setState((s) => {
    if (!panel) return { sidebarVisible: !s.sidebarVisible }
    if (s.sidebarVisible && s.sidebarPanel === panel && panel !== 'search') return { sidebarVisible: false }
    return { sidebarVisible: true, sidebarPanel: panel, searchFocusSeq: panel === 'search' ? s.searchFocusSeq + 1 : s.searchFocusSeq }
  })
}

/** Open the folder search with `text` as the query. */
export function searchInFolderFor(text: string): void {
  setState({ searchSeed: text })
  toggleSidebar('search')
}

/* ------------------------------------------------------------------ */
/* Session                                                             */
/* ------------------------------------------------------------------ */

export function persistSession(): Promise<void> {
  return api.setSession(snapshotSession(getState(), backupIdFor, (id) => editorBridge.position(id), previewScrollPositions))
}

let sessionTimer = 0
function schedulePersist(): void {
  clearTimeout(sessionTimer)
  sessionTimer = window.setTimeout(() => void persistSession().catch(console.error), 600)
}

function documentTitle(): void {
  const s = getState()
  const tab = activeTab(s)
  const parts: string[] = []
  if (tab) parts.push(`${tab.name}${isDirty(tab) ? ' •' : ''}`)
  if (s.root) parts.push(basename(s.root))
  parts.push('MarkFlow')
  const title = parts.join(' — ')
  document.title = title
  api.setDocumentState({ path: tab?.path ?? null, dirty: tab ? isDirty(tab) : false, title })
}

export function startPersistence(): void {
  let prevKey = ''
  let prevTitle = ''
  const sync = (s: ReturnType<typeof getState>, prev?: ReturnType<typeof getState>) => {
    if (prev && s.tabs === prev.tabs && s.root === prev.root && s.activeId === prev.activeId && s.sidebarVisible === prev.sidebarVisible) return
    const key = JSON.stringify([s.root, s.sidebarVisible, s.activeId, s.tabs.map((tab) =>
      [tab.id, tab.path, tab.name, tab.view.mode, tab.language, tab.encodingExplicit, backupIdFor(tab.id)]
    )])
    if (key !== prevKey) {
      prevKey = key
      if (s.ready) schedulePersist()
    }
    const tab = activeTab(s)
    const titleKey = `${tab?.id}|${tab?.name}|${tab ? isDirty(tab) : ''}|${s.root}`
    if (titleKey !== prevTitle) {
      prevTitle = titleKey
      documentTitle()
    }
  }
  sync(getState())
  useStore.subscribe(sync)
}

/* ------------------------------------------------------------------ */
/* Export                                                              */
/* ------------------------------------------------------------------ */

let blockEditFlush: (() => void) | null = null
/** The preview registers this while a block is being edited inline. */
export function registerBlockEditFlush(fn: (() => void) | null): void {
  blockEditFlush = fn
}
/** Commit an in-progress inline block edit so save / close / export see it. */
export function flushPendingEdits(): void {
  blockEditFlush?.()
}

let previewWaiter: (() => Promise<void>) | null = null
export function registerPreviewWaiter(fn: (() => Promise<void>) | null): void {
  previewWaiter = fn
}

async function withPreviewVisible<T>(fn: () => Promise<T>, light = false): Promise<T> {
  flushPendingEdits()
  const tab = activeTab()
  if (tab?.view.mode === 'edit') setState({ exportPreviewId: tab.id })
  if (light) setState({ forceLight: true })
  let timeout = 0
  try {
    await new Promise((r) => setTimeout(r, 80))
    await Promise.race([
      previewWaiter?.(),
      new Promise<never>((_, reject) => {
        timeout = window.setTimeout(() => reject(new Error('Preview timed out')), 30000)
      })
    ])
    return await fn()
  } finally {
    clearTimeout(timeout)
    if (light) setState({ forceLight: false })
    if (getState().exportPreviewId === tab?.id) setState({ exportPreviewId: null })
  }
}

function exportBaseName(tab: Tab): string {
  return basename(tab.name).replace(/\.[^.]+$/, '')
}

/** Export / print render the preview, which large files don't have. */
function largeBlocked(tab: Tab): boolean {
  if (tab.large) toast(t('large.noPreview'))
  return !!tab.large
}

let exportingPdf = false
export async function exportPdf(): Promise<void> {
  if (exportingPdf) return
  const tab = activeTab()
  if (!tab || tab.kind !== 'markdown' || largeBlocked(tab)) return
  const s = getState()
  const dir = tab.path ? dirname(tab.path) : (s.root ?? s.homeDir)
  exportingPdf = true
  try {
    const out = await withPreviewVisible(() => api.exportPDF(join(dir, exportBaseName(tab) + '.pdf')), true)
    if (out) toast(t('toast.exported', { path: out }), 'success', 4000)
  } catch (e) {
    toast(t('toast.exportFailed', { msg: errMsg(e) }), 'error')
  } finally {
    exportingPdf = false
  }
}

export async function printDocument(): Promise<void> {
  const tab = activeTab()
  if (!tab || tab.kind !== 'markdown' || largeBlocked(tab)) return
  if (exportingPdf) return
  try {
    await withPreviewVisible(() => api.print(), true)
  } catch (e) {
    toast(t('toast.exportFailed', { msg: errMsg(e) }), 'error')
  }
}

let exportingHtml = false
export async function exportHtml(): Promise<void> {
  if (exportingHtml) return
  const tab = activeTab()
  if (!tab || tab.kind !== 'markdown' || largeBlocked(tab)) return
  const s = getState()
  const dir = tab.path ? dirname(tab.path) : (s.root ?? s.homeDir)
  exportingHtml = true
  try {
    const target = await api.showSaveDialog(join(dir, exportBaseName(tab) + '.html'), [
      { name: 'HTML', extensions: ['html', 'htm'] }
    ])
    if (!target) return
    const { buildStandaloneHtml } = await import('@/lib/exportHtml')
    const html = await withPreviewVisible(async () => buildStandaloneHtml(exportBaseName(tab), dirname(target)))
    await api.writeFile(target, html)
    toast(t('toast.exported', { path: target }), 'success', 4000)
  } catch (e) {
    toast(t('toast.exportFailed', { msg: errMsg(e) }), 'error')
  } finally {
    exportingHtml = false
  }
}

/* ------------------------------------------------------------------ */
/* Menu commands                                                       */
/* ------------------------------------------------------------------ */

/**
 * The editor a command should act on: the focused CodeMirror view (main editor or an inline
 * block editor), else the main editor when it is visible and no other text field has focus.
 */
export function targetEditorView(): EditorView | null {
  const el = document.activeElement as HTMLElement | null
  const cm = el?.closest?.('.cm-editor') as HTMLElement | null
  if (cm) return EditorView.findFromDOM(cm)
  if (el && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el.isContentEditable)) return null
  const s = getState()
  const tab = activeTab(s)
  if (!tab || !isEditable(tab) || editorBridge.currentTabId !== tab.id) return null
  if (activeViewMode(s) !== 'preview') return editorBridge.view
  return null
}

function formatIfEditing(cmd: FormatCommand): void {
  const view = targetEditorView()
  if (view) editorCommand(`format-${cmd}` as MenuCommand, view)
}

/** Where a find-option toggle (⌥⌘R / ⌥⌘C / ⌥⌘W) should apply, if a find field has focus. */
function findContext(): 'editor' | 'preview' | 'folder' | null {
  const el = document.activeElement as HTMLElement | null
  if (!el) return null
  if (el.closest('.cm-find-panel')) return 'editor'
  if (el.closest('.findbar')) return 'preview'
  if (el.closest('.search-box')) return 'folder'
  return null
}

function toggleFindOption(option: 'regexp' | 'caseSensitive' | 'wholeWord'): boolean {
  const ctx = findContext()
  if (ctx === 'editor') {
    const cm = document.activeElement?.closest('.cm-editor') as HTMLElement | null
    const view = cm ? EditorView.findFromDOM(cm) : null
    return !!view && toggleSearchOption(view, option)
  }
  if (ctx === 'preview' || ctx === 'folder') {
    window.dispatchEvent(new CustomEvent(ctx === 'preview' ? 'mf-findbar-toggle' : 'mf-search-toggle', { detail: option }))
    return true
  }
  return false
}

/** Text selected in the preview (reading mode), single line only. */
function previewSelection(): string {
  const text = window.getSelection()?.toString().trim() ?? ''
  return text.includes('\n') ? '' : text
}

let findSeedSeq = 0
function seedPreviewFind(text: string): void {
  setState({ findOpen: true, findSeed: { text, seq: ++findSeedSeq } })
}

function selectTab(n: number): void {
  const tab = getState().tabs[n - 1]
  if (tab) activate(tab.id)
}

setLocationProvider((tabId) => {
  const s = getState()
  const tab = s.tabs.find((x) => x.id === tabId)
  if (!tab || !isEditable(tab)) return null
  if (activeViewMode(s) === 'preview') return Math.floor(previewTopLine())
  const view = editorBridge.view
  if (view && editorBridge.currentTabId === tabId) return view.state.doc.lineAt(view.state.selection.main.head).number - 1
  return null
})

async function navigateTo(loc: NavLocation): Promise<boolean> {
  let tab = getState().tabs.find((x) => x.id === loc.tabId) ?? getState().tabs.find((x) => loc.path && samePath(x.path, loc.path))
  if (!tab && loc.path) tab = (await openFile(loc.path)) ?? undefined
  if (!tab) return false
  setState({ activeId: tab.id })
  requestReveal(tab.id, { line: loc.line })
  return true
}

/** Bookmarks live in the editor state, but also work from reading mode. */
function runBookmark(cmd: 'bookmark-toggle' | 'bookmark-next' | 'bookmark-prev' | 'bookmark-clear'): void {
  const s = getState()
  const tab = activeTab(s)
  if (tab && activeViewMode(s) === 'preview') editorBridge.ensureReadingState(tab.id)
  const view = editorBridge.view
  if (!tab || !isEditable(tab) || !view || editorBridge.currentTabId !== tab.id) return
  const reading = activeViewMode(s) === 'preview'
  if (cmd === 'bookmark-toggle') {
    if (reading) editorBridge.revealLine(Math.floor(previewTopLine()))
    toggleBookmark(view)
    return
  }
  if (cmd === 'bookmark-clear') {
    editorCommand('bookmark-clear', view)
    return
  }
  if (!bookmarkLines(view.state).length) {
    toast(t('toast.noBookmarks'))
    return
  }
  recordJump()
  const line = gotoBookmark(view, cmd === 'bookmark-next')
  if (line >= 0 && reading) requestReveal(tab.id, { line })
}

function toggleFocusMode(): void {
  const next = !getState().focusMode
  setState({ focusMode: next })
  api.setFullScreen(next)
}

/** Find next / previous / replace / use-selection: editor when editing, else the preview find bar. */
function runFind(cmd: 'find-next' | 'find-prev' | 'replace' | 'use-selection-find'): void {
  const view = document.querySelector('.mf-table-dialog[open]') ? null : targetEditorView()
  if (view) {
    if (cmd === 'use-selection-find') seedFindFromSelection(view)
    else editorCommand(cmd, view)
    return
  }
  const s = getState()
  const tab = activeTab(s)
  if (!tab || tab.kind !== 'markdown') return
  if (cmd === 'replace') {
    // Replacing needs the source: switch to editing and open the replace field.
    setViewMode(tab.view.lastEditMode)
    setTimeout(() => editorBridge.view && openReplace(editorBridge.view), 60)
    return
  }
  // WebKit also exposes the selected query in the input as a window selection.
  const sel = findContext() === 'preview' ? '' : previewSelection()
  if (cmd === 'use-selection-find') {
    if (sel) seedPreviewFind(sel)
    return
  }
  if (!s.findOpen || sel) seedPreviewFind(sel)
  else window.dispatchEvent(new CustomEvent('mf-findbar-step', { detail: cmd === 'find-next' ? 1 : -1 }))
}

function undoRedoContextual(kind: 'undo' | 'redo'): void {
  const el = document.activeElement as HTMLElement | null
  const cm = el?.closest?.('.cm-editor') as HTMLElement | null
  const view = cm ? EditorView.findFromDOM(cm) : null
  if (view) {
    ;(kind === 'undo' ? undo : redo)(view)
    return
  }
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    document.execCommand(kind)
    return
  }
  // Reading mode: undo edits made through the preview (block edits, task checkboxes).
  if (kind === 'undo') editorBridge.undo()
  else editorBridge.redo()
}

function selectAllContextual(): void {
  const el = document.activeElement
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
    el.select()
    return
  }
  if (editorBridge.hasFocus()) {
    editorBridge.selectAll()
    return
  }
  const preview = document.querySelector('.markdown-body')
  if (preview) {
    const range = document.createRange()
    range.selectNodeContents(preview)
    const sel = window.getSelection()
    sel?.removeAllRanges()
    sel?.addRange(range)
  }
}

export function runMenuCommand(cmd: MenuCommand): void {
  if (closing) return
  const s = getState()
  if (cmd.startsWith('format-')) {
    // ⌥⌘C is both "code block" and Sublime's "toggle case" inside a find field.
    if (cmd === 'format-codeblock' && findContext()) {
      toggleFindOption('caseSensitive')
      return
    }
    formatIfEditing(cmd.slice(7) as FormatCommand)
    return
  }
  const tabMatch = /^tab-(\d)$/.exec(cmd)
  if (tabMatch) return selectTab(Number(tabMatch[1]))
  const def = COMMAND_MAP.get(cmd)
  if (def?.scope === 'editor') {
    const view = targetEditorView()
    if (!view) return
    // ⌘↩ (insert line after) finishes an inline block edit instead.
    if (cmd === 'insert-line-after' && view.dom.closest('.mf-block-editor-host')) {
      view.dom.dispatchEvent(new Event('mf-block-finish'))
      return
    }
    editorCommand(cmd, view)
    return
  }
  switch (cmd) {
    case 'new-window':
      return api.newWindow()
    case 'close-window':
      return void handleBeforeClose()
    case 'command-palette':
      return setState({ palette: '>' })
    case 'goto-heading':
      return setState({ palette: '@' })
    case 'goto-heading-project':
      return setState({ palette: '#' })
    case 'goto-line':
      return setState({ palette: ':' })
    case 'find-next':
    case 'find-prev':
    case 'replace':
    case 'use-selection-find':
      return runFind(cmd)
    case 'find-toggle-regex':
      return void toggleFindOption('regexp')
    case 'find-toggle-case':
      return void toggleFindOption('caseSensitive')
    case 'find-toggle-word':
      return void toggleFindOption('wholeWord')
    case 'jump-back':
      return void jumpBack(navigateTo)
    case 'jump-forward':
      return void jumpForward(navigateTo)
    case 'bookmark-toggle':
    case 'bookmark-next':
    case 'bookmark-prev':
    case 'bookmark-clear':
      return runBookmark(cmd)
    case 'focus-mode':
      return toggleFocusMode()
    case 'new-file':
      return newFile()
    case 'open-file':
      return void showOpenFile()
    case 'open-folder':
      return void showOpenFolder()
    case 'close-folder':
      return void closeFolder()
    case 'save':
      return void saveActive(false)
    case 'save-as':
      return void saveActive(true)
    case 'save-all':
      return void saveAll()
    case 'close-tab':
      return void closeActiveTab()
    case 'reopen-closed-tab':
      return void reopenClosedTab()
    case 'export-html':
      return void exportHtml()
    case 'export-pdf':
      return void exportPdf()
    case 'print':
      return void printDocument()
    case 'quick-open':
      return setState({ palette: '' })
    case 'find': {
      const mode = activeViewMode(s)
      const editorVisible = isEditable(activeTab(s)) && mode !== 'preview'
      if (editorVisible && (editorBridge.hasFocus() || mode === 'edit')) editorBridge.openSearch()
      else seedPreviewFind('')
      return
    }
    case 'select-all':
      return selectAllContextual()
    case 'undo':
    case 'redo':
      return undoRedoContextual(cmd)
    case 'search-in-folder':
      return toggleSidebar('search')
    case 'toggle-sidebar':
      return toggleSidebar()
    case 'show-files':
      return toggleSidebar('files')
    case 'show-outline':
      return toggleSidebar('outline')
    case 'show-search':
      return toggleSidebar('search')
    case 'view-preview':
      return setViewMode('preview')
    case 'view-edit':
      return setViewMode('edit')
    case 'view-split':
      return setViewMode('split')
    case 'toggle-view':
      return toggleViewMode()
    case 'zoom-in':
    case 'zoom-out':
    case 'zoom-reset':
      window.dispatchEvent(new CustomEvent('mf-preview-zoom', { detail: cmd }))
      return
    case 'toggle-minimap':
      return void updateSettings({ minimap: !getState().settings.minimap })
    case 'theme-light':
      return void updateSettings({ theme: 'light' })
    case 'theme-dark':
      return void updateSettings({ theme: 'dark' })
    case 'theme-system':
      return void updateSettings({ theme: 'system' })
    case 'settings':
      return setState({ settingsOpen: true })
    case 'next-tab':
      return cycleTab(1)
    case 'prev-tab':
      return cycleTab(-1)
    case 'about':
      return setState({ aboutOpen: true })
    case 'clear-recent':
      return api.clearRecent()
    case 'markdown-guide':
      return openGuide()
    case 'check-updates':
      setState({ settingsOpen: true, settingsSection: 'update' })
      return void api.checkForUpdates()
    default:
      return
  }
}
