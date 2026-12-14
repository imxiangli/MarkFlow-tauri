import { createRoot } from 'react-dom/client'
import { watchUpdateIdle, type UpdateState } from '@shared/update'
import 'katex/dist/katex.min.css'
import './styles/tokens.css'
import './styles/app.css'
import './styles/markdown.css'
import { App } from './App'
import { Logo } from './components/Logo'
import {
  applySettings,
  handleBeforeClose,
  handleFileChanged,
  idleForUpdate,
  openPathsHere,
  restoreSession,
  runMenuCommand,
  startPersistence
} from './actions'
import { startBackups } from './lib/backup'
import { installShortcuts } from './lib/shortcuts'
import { startTheme } from './lib/theme'
import { configureScrollSync } from './lib/scrollSync'
import { activeViewMode, getState, setState } from './store'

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
  const adopted = await restoreSession(init.session, init.backups)
  clearTimeout(loading)
  startBackups(adopted)

  setState({ ready: true })
  root.render(<App />)
  installShortcuts()
  startPersistence()
  if (launchPaths.length) await openPathsHere(launchPaths)
  api.rendererReady()
}

void bootstrap()
