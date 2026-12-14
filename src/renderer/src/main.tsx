import { createRoot } from 'react-dom/client'
import { watchUpdateIdle, type UpdateState } from '@shared/update'
import 'katex/dist/katex.min.css'
import './styles/tokens.css'
import './styles/app.css'
import './styles/markdown.css'
import { App } from './App'
import { ErrorBoundary } from './components/ErrorBoundary'
import { Logo } from './components/Logo'
import {
  applySettings,
  handleBeforeClose,
  handleFileChanged,
  idleForUpdate,
  openPathsHere,
  restoreSession,
  revealFolder,
  runMenuCommand,
  startPersistence
} from './actions'
import { startBackups } from './lib/backup'
import { installShortcuts } from './lib/shortcuts'
import { startTheme } from './lib/theme'
import { configureScrollSync } from './lib/scrollSync'
import { activeViewMode, getState, setState } from './store'

/** Restoring tabs may wait on a slow or unmounted volume. Show the app after this long anyway. */
const RESTORE_TIMEOUT_MS = 8000

async function bootstrap(): Promise<void> {
  const api = window.mf
  const root = createRoot(document.getElementById('root')!)
  const init = await api.getInitialState()
  setState({
    platform: init.platform,
    version: init.version,
    homeDir: init.homeDir,
    isPackaged: init.isPackaged,
    systemLocale: init.locale,
    recent: init.recent
  })
  applySettings(init.settings)
  document.documentElement.lang = getState().locale
  startTheme()
  configureScrollSync(() => {
    const s = getState()
    return s.settings.syncScroll && activeViewMode(s) === 'split'
  })

  api.onSettingsChanged((settings) => {
    applySettings(settings)
    document.documentElement.lang = getState().locale
  })
  api.onRecentChanged((recent) => setState({ recent }))
  api.onTreeChanged((tree) => {
    if (tree.path === getState().root) setState({ tree })
  })
  api.onFileChanged((path, kind) => void handleFileChanged(path, kind))
  api.onMenuCommand((cmd) => runMenuCommand(cmd))
  // Leaving full screen (green button, Esc, ⌃⌘F) also ends focus mode.
  api.onFullScreen((full) => {
    if (!full && getState().focusMode) setState({ focusMode: false })
  })
  // A second delivery can arrive while the first one is still opening its folder.
  let opening = Promise.resolve()
  api.onOpenPaths((paths) => {
    opening = opening.then(() => openPathsHere(paths)).catch((error) => console.warn('[open-paths]', error))
  })
  api.onRevealFolder((path) => void revealFolder(path).catch((error) => console.warn('[reveal-folder]', error)))
  api.onBeforeClose(() => void handleBeforeClose())
  let stopIdleWatch: (() => void) | undefined
  const applyUpdate = (update: UpdateState) => {
    stopIdleWatch?.()
    stopIdleWatch = undefined
    setState({ update })
    const generation = update.generation
    if (update.status === 'ready' && update.autoRestart && generation !== undefined) {
      stopIdleWatch = watchUpdateIdle(window, idleForUpdate, (idle) => void api.reportUpdateIdle(generation, idle))
    }
  }
  api.onUpdateState(applyUpdate)

  await api.whenBridgeListenersReady()
  void api.getUpdateState().then((update) => {
    if (!getState().update) applyUpdate(update)
  })

  // Native startup decides which windows restore. A later file-open
  // request queued during WebView startup is handled after their tabs.
  const launchPaths = init.openPaths ?? []
  // Do not expose welcome actions while the previous tabs are being rebuilt.
  const loading = window.setTimeout(() => root.render(<div className="welcome" aria-busy="true"><Logo size={64} /></div>), 200)
  // Never let a failed or stuck restore keep the window blank, or keep it from
  // telling the native side it is ready (which would queue every open request forever).
  const restoring = restoreSession(init.session, init.backups).catch((error) => {
    console.error('[restore-session]', error)
    return new Map<string, { backupId: string; content: string; path: string | null }>()
  })
  const timedOut = await Promise.race([
    restoring.then(() => false),
    new Promise<boolean>((resolve) => window.setTimeout(() => resolve(true), RESTORE_TIMEOUT_MS))
  ])
  clearTimeout(loading)

  setState({ ready: true })
  root.render(
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  )
  installShortcuts()
  let readySent = false
  const sendReady = () => {
    if (readySent) return
    readySent = true
    api.rendererReady()
  }
  // A stuck restore must not keep open requests queued in the native side forever.
  if (timedOut) sendReady()
  // Saving the session before the restore ends would overwrite it with an empty one.
  const adopted = await restoring
  startBackups(adopted)
  startPersistence()
  try {
    if (launchPaths.length) await openPathsHere(launchPaths)
  } catch (error) {
    console.warn('[launch-paths]', error)
  } finally {
    sendReady()
  }
}

bootstrap().catch((error) => {
  console.error('[bootstrap]', error)
  const el = document.getElementById('root')
  if (el) el.textContent = `MarkFlow: ${error instanceof Error ? error.message : String(error)}`
})
