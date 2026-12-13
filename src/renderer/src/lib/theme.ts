import { getCurrentWindow } from '@tauri-apps/api/window'
import hljsLight from 'highlight.js/styles/github.css?raw'
import hljsDark from 'highlight.js/styles/github-dark.css?raw'
import { getState, resolvedTheme, setState, useStore, type AppState } from '@/store'

let styleEl: HTMLStyleElement | null = null
let pageTheme: 'light' | 'dark' | null = null
/** undefined = not applied yet. null = follow the system appearance. */
let nativeTheme: 'light' | 'dark' | null | undefined

function applyPage(theme: 'light' | 'dark'): void {
  if (theme === pageTheme) return
  pageTheme = theme
  document.documentElement.dataset.theme = theme
  document.documentElement.style.colorScheme = theme
  if (!styleEl) {
    styleEl = document.createElement('style')
    styleEl.id = 'mf-hljs-theme'
    document.head.appendChild(styleEl)
  }
  styleEl.textContent = theme === 'dark' ? hljsDark : hljsLight
}

function syncSystemDark(): void {
  const systemDark = window.matchMedia('(prefers-color-scheme: dark)').matches
  if (systemDark !== getState().systemDark) setState({ systemDark })
}

/** Explicit light/dark pins the window appearance so traffic lights match the page.
 *  Follow-system clears that pin. Calling setTheme before the first paint, or
 *  clearing an appearance that was never pinned, leaves the WebView blank. */
function applyNative(theme: 'light' | 'dark' | null): void {
  if (theme === nativeTheme) return
  const previous = nativeTheme
  nativeTheme = theme
  if (theme === null && previous === undefined) return
  void getCurrentWindow()
    .setTheme(theme)
    .then(() => {
      if (theme === null) {
        syncSystemDark()
        requestAnimationFrame(syncSystemDark)
      }
    })
    .catch(() => {
      nativeTheme = undefined
    })
}

function apply(state: AppState): void {
  applyPage(resolvedTheme(state))
  if (state.forceLight) return
  applyNative(state.settings.theme === 'system' ? null : state.settings.theme)
}

export function startTheme(): void {
  const media = window.matchMedia('(prefers-color-scheme: dark)')
  media.addEventListener('change', () => setState({ systemDark: media.matches }))
  apply(useStore.getState())
  useStore.subscribe(apply)
}

export const hljsThemes = { light: hljsLight, dark: hljsDark }
