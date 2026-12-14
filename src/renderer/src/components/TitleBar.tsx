import { copyText } from '@/lib/clipboard'
import { useCallback, useLayoutEffect, useRef, useState } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { LogicalPosition } from '@tauri-apps/api/dpi'
import { ChevronDown, ChevronLeft, ChevronRight, Columns2, Eye, PanelLeft, PenLine, Plus, Settings, X } from 'lucide-react'
import { activate, closeTab, closeTabs, newFile, setViewMode, toggleSidebar } from '@/actions'
import { useT } from '@/lib/i18n'
import { dirname, relative } from '@/lib/path'
import { activeTab, activeViewMode, getState, isDirty, isNewDocument, setState, useStore, type Tab } from '@/store'
import { openContextMenu, useDropdownMenu } from './ContextMenu'
import { FileIcon } from './FileIcon'

function revealTab(tab: Element) {
  tab.scrollIntoView({ block: 'nearest', inline: 'nearest' })
}

function TabItem({ tab, active, onDragStart, onDrop }: { tab: Tab; active: boolean; onDragStart: () => void; onDrop: () => void }) {
  const t = useT()
  const dirty = isDirty(tab) && !tab.builtin
  const platform = useStore((s) => s.platform)
  const [over, setOver] = useState(false)
  const root = useStore((s) => s.root)

  const menu = (e: React.MouseEvent) => {
    const tabs = getState().tabs
    const idx = tabs.findIndex((x) => x.id === tab.id)
    openContextMenu(e, [
      { label: t('ctx.close'), onClick: () => void closeTab(tab.id) },
      { label: t('ctx.closeOthers'), onClick: () => void closeTabs(tabs.filter((x) => x.id !== tab.id).map((x) => x.id)) },
      { label: t('ctx.closeRight'), onClick: () => void closeTabs(tabs.slice(idx + 1).map((x) => x.id)) },
      { label: t('ctx.closeAll'), onClick: () => void closeTabs(tabs.map((x) => x.id)) },
      { separator: true },
      ...(isNewDocument(tab)
        ? [
            {
              label: t('ctx.setType'),
              onClick: () => {
                activate(tab.id)
                setState({ palette: `>${t('cmd.setType', { name: '' })}` })
              }
            }
          ]
        : []),
      { label: t('ctx.copyPath'), disabled: !tab.path, onClick: () => tab.path && void copyText(tab.path) },
      {
        label: t(platform === 'darwin' ? 'ctx.reveal.darwin' : platform === 'win32' ? 'ctx.reveal.win32' : 'ctx.reveal.linux'),
        disabled: !tab.path,
        onClick: () => tab.path && window.mf.showItemInFolder(tab.path)
      }
    ])
  }

  return (
    <div
      className={`tab${active ? ' active' : ''}${dirty ? ' dirty' : ''}${over ? ' drop-target' : ''}${tab.deleted ? ' deleted' : ''}`}
      title={tab.path ? (root ? relative(root, tab.path) : tab.path) : tab.name}
      onMouseDown={(e) => {
        if (e.button !== 0) return
        if (active) revealTab(e.currentTarget)
        else activate(tab.id)
      }}
      onAuxClick={(e) => {
        if (e.button === 1) void closeTab(tab.id)
      }}
      onContextMenu={menu}
      draggable
      onDragStart={(e) => {
        e.dataTransfer.effectAllowed = 'move'
        e.dataTransfer.setData('application/x-markflow-tab', tab.id)
        onDragStart()
      }}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes('application/x-markflow-tab')) {
          e.preventDefault()
          setOver(true)
        }
      }}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => {
        setOver(false)
        if (e.dataTransfer.types.includes('application/x-markflow-tab')) {
          e.preventDefault()
          onDrop()
        }
      }}
    >
      <span className="tab-icon">
        <FileIcon name={tab.name} size={14} />
      </span>
      <span className="tab-name">{tab.name}</span>
      <button
        className="tab-close"
        title={dirty ? t('tabs.dirty') : t('ctx.close')}
        onMouseDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation()
          void closeTab(tab.id)
        }}
      >
        <span className="tab-dot" />
        <X size={13} className="tab-x" />
      </button>
    </div>
  )
}

function TabBar({ compact = false }: { compact?: boolean }) {
  const t = useT()
  const tabs = useStore((s) => s.tabs)
  const activeId = useStore((s) => s.activeId)
  const focusMode = useStore((s) => s.focusMode)
  const activeIndex = tabs.findIndex((tab) => tab.id === activeId)
  const activeName = tabs[activeIndex]?.name
  const previous = tabs[activeIndex - 1]
  const next = activeIndex >= 0 ? tabs[activeIndex + 1] : undefined
  const dragId = useRef<string | null>(null)
  const strip = useRef<HTMLDivElement>(null)
  const menu = useDropdownMenu()

  // Native window commands can change tabs while the dropdown is open.
  useLayoutEffect(menu.close, [menu.close, activeId, tabs.length, focusMode])

  // Keep the close button's space, but never leave an isolated close target at either edge.
  useLayoutEffect(() => {
    const root = strip.current
    if (!root) return
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) entry.target.toggleAttribute('data-clipped', entry.intersectionRatio < 1)
      },
      { root, rootMargin: '0px 1px', threshold: 1 }
    )
    for (const tab of root.children) observer.observe(tab)
    return () => observer.disconnect()
  }, [tabs.length, activeId])

  const revealActive = useCallback(() => {
    const active = strip.current?.querySelector('.tab.active')
    if (active) revealTab(active)
  }, [])

  // Follow selection and layout changes, without undoing manual scrolling on each edit.
  useLayoutEffect(() => {
    if (!activeId || focusMode) return
    revealActive()
    window.addEventListener('resize', revealActive)
    return () => window.removeEventListener('resize', revealActive)
  }, [activeId, activeIndex, activeName, focusMode, revealActive])

  const showTabs = () => {
    const counts = new Map<string, number>()
    for (const { name } of tabs) counts.set(name, (counts.get(name) ?? 0) + 1)
    const items = tabs.map((tab) => {
      const dirty = isDirty(tab) && !tab.builtin
      const folder = tab.path && counts.get(tab.name)! > 1 ? ` — ${dirname(tab.path)}` : ''
      return {
        label: `${dirty ? '• ' : ''}${tab.name}${folder}`,
        title: tab.path ?? tab.name,
        checked: tab.id === activeId,
        onClick: () => {
          if (tab.id === activeId) revealActive()
          else activate(tab.id)
        }
      }
    })
    menu.toggle(items)
  }

  const move = (targetId: string) => {
    const from = dragId.current
    dragId.current = null
    if (!from || from === targetId) return
    const list = [...getState().tabs]
    const a = list.findIndex((x) => x.id === from)
    const b = list.findIndex((x) => x.id === targetId)
    const [item] = list.splice(a, 1)
    list.splice(b, 0, item)
    setState({ tabs: list })
  }

  return (
    <div className="tabbar separate">
      {compact && <SidebarToggle />}
      <div className="tab-controls" onMouseDown={(e) => e.preventDefault()}>
        <button className="icon-btn" title={t('menu.prevTab')} disabled={!previous} onClick={() => previous && activate(previous.id)}>
          <ChevronLeft size={16} />
        </button>
        <button className="icon-btn" title={t('menu.nextTab')} disabled={!next} onClick={() => next && activate(next.id)}>
          <ChevronRight size={16} />
        </button>
      </div>
      <div
        className="tab-strip"
        ref={strip}
        onWheel={(e) => {
          if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) e.currentTarget.scrollLeft += e.deltaY
        }}
        onDoubleClick={(e) => {
          if (e.target === e.currentTarget) newFile()
        }}
      >
        {tabs.map((tab) => (
          <TabItem
            key={tab.id}
            tab={tab}
            active={tab.id === activeId}
            onDragStart={() => (dragId.current = tab.id)}
            onDrop={() => move(tab.id)}
          />
        ))}
      </div>
      <div className="tab-controls" onMouseDown={(e) => e.preventDefault()}>
        <button className="icon-btn tab-new" onClick={newFile} title={t('menu.newFile')}>
          <Plus size={16} />
        </button>
        <button
          ref={menu.ref}
          className="icon-btn"
          title={t('tabs.all')}
          aria-haspopup="menu"
          aria-expanded={menu.expanded}
          disabled={!tabs.length}
          onClick={showTabs}
        >
          <ChevronDown size={16} />
        </button>
      </div>
      {compact && <ViewControls />}
    </div>
  )
}

function ViewSwitch() {
  const t = useT()
  const mode = useStore(activeViewMode)
  const kind = useStore((s) => activeTab(s)?.kind)
  const disabled = !kind || kind !== 'markdown'
  const items = [
    { id: 'preview' as const, icon: <Eye size={15} />, label: t('view.preview') },
    { id: 'edit' as const, icon: <PenLine size={15} />, label: t('view.edit') },
    { id: 'split' as const, icon: <Columns2 size={15} />, label: t('view.split') }
  ]
  return (
    <div className={`view-switch${disabled ? ' disabled' : ''}`}>
      {items.map((x) => (
        <button
          key={x.id}
          className={mode === x.id ? 'active' : ''}
          title={x.label}
          aria-label={x.label}
          aria-pressed={mode === x.id}
          disabled={disabled}
          onClick={() => setViewMode(x.id)}
        >
          {x.icon}
          <span>{x.label}</span>
        </button>
      ))}
    </div>
  )
}

/** macOS overlay title bars cannot use the async `startDragging` command: the mouse event is already gone. */
function dragWindow(e: React.MouseEvent) {
  if (e.button !== 0) return
  const el = e.target instanceof Element ? e.target : null
  if (!el || el.closest('button, a, input, select, textarea, .tab, .view-switch')) return
  e.preventDefault()
  const win = getCurrentWindow()
  if (e.detail >= 2) {
    void win.toggleMaximize()
    return
  }
  const startX = e.screenX
  const startY = e.screenY
  let origin: { x: number; y: number } | null = null
  let delta: { x: number; y: number } | null = null
  const place = () => {
    if (!origin || !delta) return
    void win.setPosition(new LogicalPosition(origin.x + delta.x, origin.y + delta.y))
  }
  // Moving the window leaves the cursor still, so the page slides underneath and
  // WebKit treats that as a text drag across the title, tabs, and editor.
  const blockSelect = (ev: Event) => ev.preventDefault()
  document.body.classList.add('window-dragging')
  document.addEventListener('selectstart', blockSelect, true)
  window.getSelection()?.removeAllRanges()
  void Promise.all([win.isMaximized(), win.outerPosition(), win.scaleFactor()]).then(async ([maximized, pos, scale]) => {
    if (maximized) await win.unmaximize()
    const frame = maximized ? await win.outerPosition() : pos
    origin = { x: frame.x / scale, y: frame.y / scale }
    place()
  })
  const move = (ev: MouseEvent) => {
    ev.preventDefault()
    window.getSelection()?.removeAllRanges()
    delta = { x: ev.screenX - startX, y: ev.screenY - startY }
    place()
  }
  const up = () => {
    window.removeEventListener('mousemove', move)
    window.removeEventListener('mouseup', up)
    document.removeEventListener('selectstart', blockSelect, true)
    document.body.classList.remove('window-dragging')
    window.getSelection()?.removeAllRanges()
  }
  window.addEventListener('mousemove', move)
  window.addEventListener('mouseup', up)
}

function SidebarToggle() {
  const t = useT()
  const visible = useStore((s) => s.sidebarVisible)
  return (
    <button
      className={`icon-btn${visible ? ' on' : ''}`}
      title={t('view.toggleSidebar')}
      aria-pressed={visible}
      onClick={() => toggleSidebar()}
    >
      <PanelLeft size={16} />
    </button>
  )
}

function ViewControls() {
  const t = useT()
  return (
    <>
      <ViewSwitch />
      <button className="icon-btn" title={t('view.settings')} onClick={() => setState({ settingsOpen: true })}>
        <Settings size={18} />
      </button>
    </>
  )
}

export function TitleBar() {
  const platform = useStore((s) => s.platform)
  const documentTitle = useStore((s) => activeTab(s)?.name)
  // Windows already provides a native document title and window controls.
  if (platform === 'win32') return <TabBar compact />

  return (
    <>
      <header
        className={`titlebar${platform === 'darwin' ? ' mac' : ''}`}
        onMouseDown={platform === 'darwin' ? dragWindow : undefined}
      >
        <SidebarToggle />
        {platform === 'darwin' && <div className="titlebar-drag-region" />}
        <div className="titlebar-document">
          <span>{documentTitle || 'MarkFlow'}</span>
        </div>
        <ViewControls />
      </header>
      <TabBar />
    </>
  )
}
