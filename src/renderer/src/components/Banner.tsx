import { TriangleAlert } from 'lucide-react'
import { closeTab, reloadTab, saveTab } from '@/actions'
import { useT } from '@/lib/i18n'
import { activeTab, useStore } from '@/store'

export function Banner() {
  const t = useT()
  const tab = useStore((s) => activeTab(s))
  const autoSave = useStore((s) => s.settings.autoSave)
  if (!tab || (!tab.externalChange && !tab.deleted)) return null
  return (
    <div className="banner">
      <TriangleAlert size={15} />
      <span>
        {tab.deleted ? t('banner.deleted') : t('banner.changed')}
        {autoSave && ' ' + t('banner.autoSavePaused')}
      </span>
      <span className="banner-spacer" />
      <button className="btn small primary" onClick={() => void saveTab(tab.id, { saveAs: true })}>
        {t('menu.saveAs')}
      </button>
      <button className="btn small" onClick={() => void saveTab(tab.id)}>
        {t(tab.deleted ? 'common.recreate' : 'common.keepMine')}
      </button>
      {tab.deleted ? (
        <button className="btn small" onClick={() => void closeTab(tab.id)}>
          {t('common.close')}
        </button>
      ) : (
        <button className="btn small" onClick={() => void reloadTab(tab.id)}>
          {t('common.reload')}
        </button>
      )}
    </div>
  )
}
