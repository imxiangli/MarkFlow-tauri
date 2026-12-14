import type { BackupEntry, SessionState, SessionTab } from '@shared/types'
import type { AppState } from '../store.ts'
import { pathKey, samePath } from './path.ts'

export function snapshotSession(
  state: Pick<AppState, 'root' | 'tabs' | 'activeId' | 'sidebarVisible'>,
  backupIdFor: (id: string) => string | undefined,
  editorPosition: (id: string) => SessionTab['editor'],
  previewPositions: ReadonlyMap<string, number>
): SessionState {
  const tabs: SessionTab[] = []
  let activeTab: number | null = null
  for (const tab of state.tabs) {
    const backupId = backupIdFor(tab.id)
    // A discarded draft has no backup. Never recreate it as an empty document.
    if (!tab.path && !tab.builtin && !backupId && tab.content !== '') continue
    if (tab.id === state.activeId) activeTab = tabs.length
    tabs.push({
      path: tab.path,
      backupId,
      guide: tab.builtin || undefined,
      untitled: !tab.path && !tab.builtin && (tab.kind === 'text' || tab.kind === 'markdown')
        ? { name: tab.name, kind: tab.kind, autoType: tab.autoType }
        : undefined,
      view: tab.view,
      language: tab.language,
      encoding: tab.encodingExplicit ? tab.encoding : undefined,
      editor: editorPosition(tab.id),
      previewTop: previewPositions.get(tab.id)
    })
  }
  return {
    root: state.root,
    sidebarVisible: state.sidebarVisible,
    files: tabs.flatMap((tab) => tab.path ? [tab.path] : []),
    active: activeTab === null ? null : tabs[activeTab].path,
    tabs,
    activeTab
  }
}

interface RestoreItem {
  tab: SessionTab
  backup?: BackupEntry
  active: boolean
}

/** Match drafts before opening anything. Backup timestamps do not encode tab order. */
export function planSession(session: SessionState | null, backups: BackupEntry[]): RestoreItem[] {
  const pending = new Map(backups.map((b) => [b.id, b]))
  const byPath = new Map(backups.flatMap((b) => b.path ? [[pathKey(b.path), b] as const] : []))
  const seen = new Set<string>()
  const items: RestoreItem[] = []
  function add(tab: SessionTab, index?: number) {
    if (tab.path != null && typeof tab.path !== 'string') return
    const key = tab.path && pathKey(tab.path)
    if (key && seen.has(key)) return
    const match = tab.backupId ? pending.get(tab.backupId) : undefined
    // A crash during a rename can leave the session and backup out of sync.
    // Never attach recovered text to a different file.
    const backup = match && (match.path === tab.path || samePath(match.path, tab.path))
      ? match
      : key ? byPath.get(key) : undefined
    if (backup) pending.delete(backup.id)
    if (key) seen.add(key)
    // The backup may already have been saved or explicitly discarded.
    if (!key && !backup && (tab.backupId || (!tab.guide && !tab.untitled))) return
    const active = session?.activeTab != null ? index === session.activeTab : samePath(tab.path, session?.active)
    items.push({ tab, backup, active })
  }
  session?.tabs?.forEach(add)
  // Old sessions and newly imported files have paths but no tab metadata.
  for (const path of session?.files ?? []) add({ path })
  for (const backup of pending.values()) {
    // Preserve a second draft of the same file as a separate untitled document.
    const path = backup.path && seen.has(pathKey(backup.path)) ? null : backup.path
    if (path) seen.add(pathKey(path))
    items.push({ tab: { path }, backup, active: false })
  }
  return items
}
