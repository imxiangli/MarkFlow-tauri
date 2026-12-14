import { RefreshCw } from 'lucide-react'
import { updatePercent, type UpdateState } from '@shared/update'
import { updateSettings } from '@/actions'
import { useT, type TFunction } from '@/lib/i18n'
import { useStore } from '@/store'

export function describeUpdate(u: UpdateState, t: TFunction): string {
  switch (u.status) {
    case 'disabled':
      if (u.disabledReason === 'dev') return t('update.devDisabled')
      return u.disabledReason === 'package-manager' ? t('update.packageManager') : t('update.noUrl')
    case 'checking':
      return t('update.checking')
    case 'up-to-date':
      return t('update.upToDate')
    case 'available':
      return t('update.available', { version: u.latestVersion ?? '' })
    case 'downloading': {
      const percent = updatePercent(u)
      return percent === null ? t('update.downloadingUnknown') : t('update.downloading', { percent })
    }
    case 'ready':
      return t(u.autoRestart ? 'update.waiting' : 'update.ready', { version: u.latestVersion ?? '' })
    case 'restarting':
      return t('update.restarting')
    case 'error':
      return t('update.error', { msg: u.error ?? '' })
    default:
      return t('update.checkHint')
  }
}

function Toggle({ k, label }: { k: 'autoCheckUpdates' | 'autoDownloadUpdates'; label: string }) {
  const value = useStore((s) => s.settings[k])
  return (
    <label className="setting-row check">
      <input type="checkbox" checked={value} onChange={(e) => void updateSettings({ [k]: e.target.checked })} />
      <span>{label}</span>
    </label>
  )
}

export function UpdatePanel() {
  const t = useT()
  const u = useStore((s) => s.update)
  const updateUrl = useStore((s) => s.settings.updateUrl)
  if (!u) return null
  const busy = u.status === 'checking' || u.status === 'downloading' || u.status === 'restarting'
  const percent = updatePercent(u)

  return (
    <>
      <h3>{t('settings.update')}</h3>
      <div className="update-card">
        <div className="update-version">
          <span className="setting-label">{t('update.current')}</span>
          <strong>v{u.currentVersion}</strong>
        </div>
        <p role="status" className={`update-status ${u.status}`}>{describeUpdate(u, t)}</p>
        {u.status === 'available' && u.error && (
          <p className="update-status error">{t('update.error', { msg: u.error })}</p>
        )}
        {u.status === 'downloading' && percent !== null && (
          <div className="update-progress">
            <div style={{ width: `${percent}%` }} />
          </div>
        )}
        {u.notes && (u.status === 'available' || u.status === 'ready') && (
          <details className="update-notes" open>
            <summary>{t('update.notes')}</summary>
            <pre>{u.notes}</pre>
          </details>
        )}
        <div className="update-actions">
          {u.status === 'ready' ? (
            <button className="btn primary" onClick={() => void window.mf.installUpdate()}>
              {t('update.restart')}
            </button>
          ) : u.status === 'available' ? (
            <button className="btn primary" onClick={() => void window.mf.downloadUpdate()}>
              {t('update.download')}
            </button>
          ) : (
            <button className="btn" disabled={busy || u.status === 'disabled'} title={t('update.checkHint')} onClick={() => void window.mf.checkForUpdates()}>
              <RefreshCw size={14} className={busy ? 'spin' : ''} /> {t('update.check')}
            </button>
          )}
        </div>
        {u.lastChecked ? (
          <p className="setting-desc small">{t('update.lastChecked', { time: new Date(u.lastChecked).toLocaleString() })}</p>
        ) : null}
      </div>
      <Toggle k="autoCheckUpdates" label={t('update.autoCheck')} />
      <Toggle k="autoDownloadUpdates" label={t('update.autoDownload')} />
      <label className="setting-row">
        <span className="setting-label">{t('update.server')}</span>
        <span className="setting-control">
          <input
            type="text"
            defaultValue={updateUrl}
            key={updateUrl}
            disabled={busy}
            placeholder={t('update.serverPlaceholder', { source: u.source })}
            spellCheck={false}
            onBlur={(e) => e.target.value.trim() !== updateUrl && void updateSettings({ updateUrl: e.target.value.trim() })}
            onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
          />
        </span>
      </label>
      <p className="setting-desc small">{t('update.serverHint')}</p>
    </>
  )
}
