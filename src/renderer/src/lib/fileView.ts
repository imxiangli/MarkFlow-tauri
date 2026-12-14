import type { ViewMode } from '@shared/types'
import { isInside, pathKey } from './path.ts'

export interface FileView {
  mode: ViewMode
  /** Where the reading/editing shortcut returns from reading mode. */
  lastEditMode: 'edit' | 'split'
}

const PREFIX = 'markflow.fileView:'

export function selectView(mode: ViewMode, previous?: FileView): FileView {
  return { mode, lastEditMode: mode === 'preview' ? previous?.lastEditMode ?? 'split' : mode }
}

export function initialView(path: string | null, fallback: ViewMode): FileView {
  if (path) {
    try {
      const view = JSON.parse(localStorage.getItem(PREFIX + pathKey(path)) ?? 'null')
      if (view?.mode === 'edit' || view?.mode === 'split') return selectView(view.mode)
      if (view?.mode === 'preview' && (view.lastEditMode === 'edit' || view.lastEditMode === 'split')) {
        return selectView('preview', view)
      }
    } catch {
      // Missing or corrupt preferences must never prevent opening a file.
    }
  }
  return selectView(fallback)
}

export function rememberView(path: string, view: FileView): void {
  try {
    localStorage.setItem(PREFIX + pathKey(path), JSON.stringify(view))
  } catch {
    // The tab still owns its view when storage is unavailable.
  }
}

/** Keep preferences with a renamed file or folder. A null target means deletion. */
export function moveFileViews(path: string, target: string | null): void {
  const from = pathKey(path)
  const to = target && pathKey(target)
  if (from === to) return
  try {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(PREFIX + from)) continue
      const file = key.slice(PREFIX.length)
      if (!isInside(file, from)) continue
      const value = localStorage.getItem(key)
      if (to && value !== null) localStorage.setItem(PREFIX + to + file.slice(from.length), value)
      localStorage.removeItem(key)
    }
  } catch {
    // A completed filesystem operation does not depend on view preferences.
  }
}
