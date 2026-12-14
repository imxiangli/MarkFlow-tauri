import { invoke } from '@tauri-apps/api/core'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { save } from '@tauri-apps/plugin-dialog'
import { writeText, readText } from '@tauri-apps/plugin-clipboard-manager'
import { toAssetUrl } from '@shared/constants'
import { chordPrefix, normalizeStroke, strokeFromEvent } from '@shared/keybindings'
import type { FileChangeKind, MarkFlowAPI, MenuCommand } from '@shared/types'
import { showMessageBox } from './messageBox'

const platform =
  (typeof navigator !== 'undefined' && navigator.platform?.includes('Mac')
    ? 'darwin'
    : typeof navigator !== 'undefined' && navigator.userAgent.includes('Windows')
      ? 'win32'
      : 'linux') as MarkFlowAPI['platform']

/** Drag-and-drop File objects have no path on WKWebView; native drop events fill this map. */
const filePathByKey = new Map<string, string>()

function fileKey(file: File): string {
  return `${file.name}\0${file.size}\0${file.lastModified}`
}

export function registerDroppedFile(file: File, path: string): void {
  filePathByKey.set(fileKey(file), path)
}

const listenReady: Promise<unknown>[] = []

/** Wait until all `on*` bridge listeners are registered (avoids missing early `emit`). */
export function whenBridgeListenersReady(): Promise<void> {
  return Promise.all(listenReady).then(() => undefined)
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function on(channel: string, cb: (...args: any[]) => void): () => void {
  let unlisten: UnlistenFn | null = null
  listenReady.push(
    getCurrentWindow().listen(channel, (e) => {
      // Pass the payload through as one value. Recent files and the file tree are arrays;
      // spreading them makes the callback treat the first entry as the whole list.
      cb(e.payload)
    }).then((fn) => {
      unlisten = fn
    })
  )
  return () => {
    void unlisten?.()
  }
}

const CHORD_TIMEOUT = 2500

function installChordDispatcher(onChord: (key: string) => void, onPending: (prefix: string | null) => void): () => void {
  const prefix = normalizeStroke(chordPrefix(platform))
  let pending = false
  let timer: ReturnType<typeof setTimeout> | null = null
  const reset = () => {
    pending = false
    if (timer) clearTimeout(timer)
    timer = null
    onPending(null)
  }
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.type !== 'keydown' || e.isComposing) return
    const stroke = strokeFromEvent(e, platform)
    if (!stroke) return
    if (pending) {
      e.preventDefault()
      e.stopPropagation()
      reset()
      if (stroke !== 'Escape') onChord(`${prefix} ${normalizeStroke(stroke)}`)
      return
    }
    if (normalizeStroke(stroke) === prefix && !e.repeat) {
      e.preventDefault()
      e.stopPropagation()
      pending = true
      onPending(prefix)
      timer = setTimeout(reset, CHORD_TIMEOUT)
    }
  }
  window.addEventListener('keydown', onKeyDown, true)
  return () => {
    window.removeEventListener('keydown', onKeyDown, true)
    reset()
  }
}

export function installMarkFlowBridge(): void {
  const chordSubs = new Set<(key: string) => void>()
  const pendingSubs = new Set<(prefix: string | null) => void>()
  let chordCleanup: (() => void) | null = null

  const windowArgs = <T extends Record<string, unknown>>(args?: T) => ({
    ...args,
    windowLabel: getCurrentWindow().label
  })

  const api: MarkFlowAPI = {
    platform,
    getInitialState: () => invoke('mf_get_initial_state'),
    rendererReady: () => {
      void invoke('mf_renderer_ready2')
    },
    forwardOpenPaths: (paths) => invoke('mf_forward_open_paths', { paths }),
    onOpenPaths: (cb) => on('mf:open-paths', cb),
    onRevealFolder: (cb) => on('mf:reveal-folder', cb),
    onMenuCommand: (cb) =>
      on('mf:menu-command', (payload) => {
        const [cmd, arg] = payload as [MenuCommand, unknown]
        cb(cmd, arg)
      }),
    onBeforeClose: (cb) => on('mf:before-close', cb),
    onSettingsChanged: (cb) => on('mf:settings-changed', cb),
    onRecentChanged: (cb) => on('mf:recent-changed', cb),
    onTreeChanged: (cb) => on('mf:tree-changed', cb),
    onFileChanged: (cb) =>
      on('mf:file-changed', (payload) => {
        const [path, kind] = payload as [string, FileChangeKind]
        cb(path, kind)
      }),
    closeWindow: () => {
      return invoke<void>('mf_close_window', windowArgs())
    },
    closeCancelled: () => {
      void invoke('mf_close_cancelled')
    },
    newWindow: () => {
      void invoke('mf_new_window')
    },

    showOpenFile: (defaultPath) => invoke('mf_show_open_file', { defaultPath }),
    showOpenFolder: () => invoke('mf_show_open_folder'),
    showSaveDialog: (defaultPath, filters) => save({
      defaultPath,
      filters: filters ?? [
        { name: 'Markdown', extensions: ['md', 'markdown', 'mdx', 'qmd', 'rmd'] },
        { name: 'All files', extensions: ['*'] }
      ]
    }),
    showMessageBox: (options) => showMessageBox(platform, options),

    readFile: (path, encoding) => invoke('mf_read_file', { path, encoding }),
    writeFile: (path, content, options) => invoke('mf_write_file', { path, content, options }),
    fileIcon: (path) => invoke('mf_file_icon', { path }),
    largeOpen: (path, encoding) => invoke('mf_large_open', { path, encoding }),
    largeRead: async (id) => {
      // The custom IPC protocol returns an ArrayBuffer. postMessage falls back to a byte array.
      const bytes = await invoke<ArrayBuffer | number[]>('mf_large_read', { id })
      return Array.isArray(bytes) ? Uint8Array.from(bytes).buffer : bytes
    },
    largeClose: (id) => invoke('mf_large_close', { id }),
    largeWriteBegin: (path, options) => invoke('mf_large_write_begin', { path, options }),
    largeWriteChunk: (id, text) => invoke('mf_large_write_chunk', { id, text }),
    largeWriteEnd: (id) => invoke('mf_large_write_end', { id }),
    largeWriteAbort: (id) => invoke('mf_large_write_abort', { id }),
    stat: (path) => invoke('mf_stat', { path }),
    createFile: (path, content) => invoke('mf_create_file', { path, content }),
    createDir: (path) => invoke('mf_create_dir', { path }),
    rename: (oldPath, newPath) => invoke('mf_rename', { oldPath, newPath }),
    trash: (path) => invoke('mf_trash', { path }),
    saveImage: (dir, fileName, data) => invoke('mf_save_image', { dir, fileName, data: Array.from(new Uint8Array(data)) }),
    copyFile: (src, dest) => invoke('mf_copy_file', { src, dest }),

    openWorkspace: (root, options) => invoke('mf_open_workspace', { root, options }),
    refreshWorkspace: (options) => invoke('mf_refresh_workspace', { options }),
    closeWorkspace: () => invoke('mf_close_workspace'),
    watchFiles: (files) => {
      void invoke('mf_watch_files', { files })
    },
    searchInFolder: (root, query, options) => invoke('mf_search', { root, query, options }),

    openExternal: (url) => invoke('mf_open_external', { url }),
    importLegacy: () => invoke("mf_import_legacy"),
    readLegal: () => invoke('mf_read_legal'),
    showItemInFolder: (path) => {
      void invoke('mf_show_item_in_folder', { path })
    },
    openPath: (path) => invoke('mf_open_path', { path }),
    copyText: (text) => writeText(text),
    readClipboardText: () => readText(),
    editAction: (action) => {
      void emit('mf:edit-action', { action })
      document.execCommand(action)
    },
    copyImage: (src) => invoke('mf_copy_image', { src }),
    setFullScreen: (flag) => {
      void getCurrentWindow().setFullscreen(flag)
    },
    onFullScreen: (cb) => {
      const win = getCurrentWindow()
      const onEnter = () => cb(true)
      const onLeave = () => cb(false)
      void win.onResized(() => {
        void win.isFullscreen().then(cb)
      })
      void win.isFullscreen().then(cb)
      return () => {
        onEnter()
        onLeave()
      }
    },
    onChord: (cb) => {
      chordSubs.add(cb)
      if (!chordCleanup) {
        chordCleanup = installChordDispatcher(
          (key) => chordSubs.forEach((fn) => fn(key)),
          (prefix) => pendingSubs.forEach((fn) => fn(prefix))
        )
      }
      return () => {
        chordSubs.delete(cb)
        if (!chordSubs.size && chordCleanup) {
          chordCleanup()
          chordCleanup = null
        }
      }
    },
    onChordPending: (cb) => {
      pendingSubs.add(cb)
      return () => pendingSubs.delete(cb)
    },
    listHeadings: (root, options) => invoke('mf_list_headings', { root, options }),

    setSettings: (partial) => invoke('mf_set_settings', { partial }),
    addRecent: (path, kind) => {
      void invoke('mf_add_recent', { path, kind })
    },
    clearRecent: () => {
      void invoke('mf_clear_recent')
    },
    setSession: (session) => {
      return invoke<void>('mf_set_session', { session })
    },
    setDocumentState: (state) => {
      void invoke('mf_set_document_state', windowArgs({ state }))
    },

    exportPDF: (defaultPath) => invoke('mf_export_pdf', windowArgs({ defaultPath })),
    print: () => invoke('mf_print', windowArgs()),
    getDefaultEditor: () => invoke('mf_get_default_editor'),
    setDefaultEditor: (enabled) => invoke('mf_set_default_editor', { enabled }),
    openDefaultAppsSettings: () => invoke('mf_open_default_apps_settings'),

    writeBackup: (entry) => invoke('mf_backup_write', { entry }),
    deleteBackups: (ids) => invoke('mf_backup_delete', { ids }),
    stashBackups: (ids) => invoke('mf_backup_stash', { ids }),

    getUpdateState: () => invoke('mf_update_state'),
    checkForUpdates: () => invoke('mf_update_check'),
    downloadUpdate: () => invoke('mf_update_download'),
    reportUpdateIdle: (generation, idle) => invoke('mf_update_idle', { generation, idle }),
    installUpdate: () => invoke('mf_update_install'),
    onUpdateState: (cb) => on('mf:update-state', cb),

    whenBridgeListenersReady,

    getPathForFile: (file) => filePathByKey.get(fileKey(file)) ?? '',
    toAssetUrl
  }

  window.mf = api

  void listen<{ paths: string[] }>('mf:drag-paths', (e) => {
    const paths = e.payload?.paths
    if (!paths?.length) return
    // paths are delivered via open-paths by Rust; this event is for correlation only
    void paths
  })

  void getCurrentWindow().onDragDropEvent((event) => {
    if (event.payload.type === 'drop') {
      const paths = event.payload.paths
      if (paths.length) {
        void api.forwardOpenPaths(paths)
      }
    }
  })
}
