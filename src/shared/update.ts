/** Snapshot broadcast by the process-wide Tauri updater. */
export interface UpdateState {
  status: 'idle' | 'disabled' | 'checking' | 'up-to-date' | 'available' | 'downloading' | 'ready' | 'restarting' | 'error'
  currentVersion: string
  latestVersion?: string | null
  notes?: string | null
  total?: number | null
  downloaded?: number
  source: string
  error?: string | null
  disabledReason?: 'no-url' | 'dev' | 'package-manager' | null
  lastChecked?: number
  autoRestart?: boolean
  generation?: number
}

export function updatePercent(u: UpdateState): number | null {
  return u.total ? Math.min(100, Math.round(((u.downloaded ?? 0) / u.total) * 100)) : null
}

/** Only run while a manual update is waiting. A busy window can revoke its
 * vote while the other windows are still saving or editing. */
export function watchUpdateIdle(events: EventTarget, isIdle: () => boolean, report: (idle: boolean) => void): () => void {
  let since = Date.now()
  let reported = false
  const activity = () => {
    since = Date.now()
    if (reported) {
      reported = false
      report(false)
    }
  }
  const inputs = ['keydown', 'pointerdown', 'wheel', 'input']
  for (const type of inputs) events.addEventListener(type, activity, true)
  const timer = setInterval(() => {
    if (!isIdle()) activity()
    else if (!reported && Date.now() - since >= 3000) {
      reported = true
      report(true)
    }
  }, 250)
  return () => {
    clearInterval(timer)
    for (const type of inputs) events.removeEventListener(type, activity, true)
  }
}
