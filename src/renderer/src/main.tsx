import { createRoot } from 'react-dom/client'
import 'katex/dist/katex.min.css'
import './styles/tokens.css'
import './styles/app.css'
import './styles/markdown.css'
import { App } from './App'
import {
  activate,
  applySettings,
  handleBeforeClose,
  handleFileChanged,
  openFile,
  openFolder,
  openPathsHere,
  restoreBackups,
  runMenuCommand,
  startPersistence
} from './actions'
import { startBackups } from './lib/backup'
import { installShortcuts } from './lib/shortcuts'
import { startTheme } from './lib/theme'
import { configureScrollSync } from './lib/scrollSync'
import { getState, setState } from './store'
import { samePath } from './lib/path'

async function bootstrap(): Promise<void> {
  const api = window.mf
  createRoot(document.getElementById('root')!).render(<App />)
  const init = await api.getInitialState()
  setState({
    platform: init.platform,
    version: init.version,
    homeDir: init.homeDir,
    isPackaged: init.isPackaged,
    systemLocale: init.locale,
    recent: init.recent,
    viewMode: init.settings.viewMode,
    lastEditMode: init.settings.viewMode === 'edit' ? 'edit' : 'split'
  })
  applySettings(init.settings)
  document.documentElement.lang = getState().locale
  startTheme()
  configureScrollSync(() => {
    const s = getState()
    return s.settings.syncScroll && s.viewMode === 'split'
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
  installShortcuts()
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
  api.onUpdateState((update) => setState({ update }))
  void api.getUpdateState().then((update) => setState({ update }))

  await api.whenBridgeListenersReady()

  // Restore the previous session only when no launch paths were passed (matches Electron).
  const launchPaths = init.openPaths ?? []
  if (!launchPaths.length && init.session) {
    const session = init.session
    if (session.root && (await api.stat(session.root))?.isDirectory) await openFolder(session.root, { quiet: true })
    for (const file of session.files) {
      if ((await api.stat(file))?.isFile) await openFile(file)
    }
    const active = getState().tabs.find((t) => samePath(t.path, session.active))
    if (active) activate(active.id)
  }

  // Bring back unsaved work from a crash / forced quit, then keep backing up from here on.
  const adopted = init.backups.length ? await restoreBackups(init.backups) : new Map()
  startBackups(adopted)

  setState({ ready: true })
  startPersistence()
  if (launchPaths.length) await openPathsHere(launchPaths)
  api.rendererReady()
}

void bootstrap()
