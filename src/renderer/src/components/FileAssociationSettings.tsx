import { useEffect, useRef, useState } from 'react'
import type { DefaultEditorState } from '@shared/types'
import { useT } from '@/lib/i18n'
import { useStore } from '@/store'

function errorMessage(error: unknown): string {
  return String(error instanceof Error ? error.message : error)
    .replace(/^Error invoking remote method '[^']+': (?:Error: )?/, '')
}

export function FileAssociationSettings() {
  const t = useT()
  const isPackaged = useStore((s) => s.isPackaged)
  const windows = useStore((s) => s.platform === 'win32')
  const [state, setState] = useState<DefaultEditorState>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const checkbox = useRef<HTMLInputElement>(null)
  const mixed = !!state && state.selected > 0 && state.selected < state.total

  useEffect(() => {
    if (checkbox.current) checkbox.current.indeterminate = mixed
  }, [mixed, busy])

  useEffect(() => {
    if (!isPackaged || windows || busy) return
    let active = true
    const refresh = () => {
      void window.mf.getDefaultEditor().then(
        (status) => { if (active) setState(status) },
        (err) => { if (active) setError(errorMessage(err)) }
      )
    }
    refresh()
    window.addEventListener('focus', refresh)
    return () => {
      active = false
      window.removeEventListener('focus', refresh)
    }
  }, [isPackaged, windows, busy])

  async function changeDefault(enabled: boolean) {
    setBusy(true)
    setError('')
    try {
      const status = await window.mf.setDefaultEditor(enabled)
      setState(status)
      if (status.selected !== (enabled ? status.total : 0) && (status.selected === 0 || status.selected === status.total)) {
        setError(t('settings.defaultEditorUnchanged'))
      }
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  async function openWindowsSettings() {
    setBusy(true)
    setError('')
    try {
      await window.mf.openDefaultAppsSettings()
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <h3>{t('settings.fileAssociation')}</h3>
      <p id="default-editor-description" className="setting-desc">
        {t(windows ? 'settings.defaultEditorWindows' : 'settings.fileAssociationDesc')}
      </p>
      {windows ? (
        <button className="btn" disabled={!isPackaged || busy} onClick={() => void openWindowsSettings()}>
          {t('settings.openDefaultApps')}
        </button>
      ) : (
        <>
          <label className="setting-row check">
            <input
              ref={checkbox}
              type="checkbox"
              checked={!!state?.total && state.selected === state.total}
              aria-checked={mixed ? 'mixed' : undefined}
              aria-describedby="default-editor-description"
              disabled={!isPackaged || !state || busy}
              onChange={(e) => void changeDefault(e.target.checked)}
            />
            <span>{t('settings.setDefaultEditor')}</span>
          </label>
          {mixed && state && (
            <>
              <p className="setting-desc" role="status">{t('settings.defaultEditorPartial', { ...state })}</p>
              <button className="btn" disabled={busy} onClick={() => void changeDefault(false)}>
                {t('settings.clearDefaultEditor')}
              </button>
            </>
          )}
        </>
      )}
      {!isPackaged && <p className="setting-desc">{t('settings.setDefaultDev')}</p>}
      {isPackaged && error && <p className="setting-desc" role="status">{t('settings.defaultEditorError', { msg: error })}</p>}
    </>
  )
}
