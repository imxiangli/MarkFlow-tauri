import { readdir, realpath } from 'node:fs/promises'
import { homedir } from 'node:os'
import { basename, isAbsolute, join } from 'node:path'
import associations from '../shared/file-associations.json' with { type: 'json' }
import type { DefaultEditorState } from '../shared/types'
import { readOptional, writeAtomic } from './association-files.ts'

const desktopFile = 'markflow.desktop'
const defaultsHeader = '[Default Applications]'

function userDir(value: string | undefined, fallback: string): string {
  return value && isAbsolute(value) ? value : join(homedir(), fallback)
}

async function desktopRegistration(dataHome: string): Promise<{ id: string; types: string[] }> {
  const launched = process.env.GIO_LAUNCHED_DESKTOP_FILE
  const dataDirs = (process.env.XDG_DATA_DIRS || '/usr/local/share:/usr/share').split(':').filter(isAbsolute)
  const directories = [dataHome, ...dataDirs].map((dir) => join(dir, 'applications'))
  const candidates = directories.map((dir) => join(dir, desktopFile))
  if (process.env.APPIMAGE) {
    // Desktop integration can give an AppImage a generated desktop file ID.
    const integrated = await readdir(directories[0]).catch(() => [])
    candidates.unshift(...integrated
      .filter((name) => /^appimagekit[_-].*markflow.*\.desktop$/i.test(name))
      .map((name) => join(directories[0], name)))
    if (launched && isAbsolute(launched)) candidates.unshift(launched)
  }
  for (const candidate of candidates) {
    const id = basename(candidate)
    if (!/^[\w.-]+\.desktop$/.test(id)) continue
    const content = await readOptional(candidate)
    if (!content || !/^StartupWMClass=MarkFlow\s*$/m.test(content)) continue
    const advertised = /^MimeType=([^\r\n]*)/m.exec(content)?.[1].split(';')
    const types = associations.linux.filter((type) => advertised?.includes(type))
    if (types.length) return { id, types }
  }
  throw new Error('MarkFlow desktop entry not found. Install the .deb package or integrate the AppImage with your desktop.')
}

function defaultEntry(line: string): [string, string[]] | undefined {
  const match = /^([^#;=\s]+)\s*=\s*(.*)$/.exec(line.trim())
  if (match) return [match[1], match[2].split(';').map((id) => id.trim()).filter(Boolean)]
}

function readDefaults(content: string): Map<string, string[]> {
  const entries = new Map<string, string[]>()
  let inDefaults = false
  for (const line of content.split(/\r?\n/)) {
    const section = line.trim()
    if (section.startsWith('[')) inDefaults = section === defaultsHeader
    if (!inDefaults) continue
    const entry = defaultEntry(line)
    if (entry) entries.set(...entry)
  }
  return entries
}

export function updateMimeDefaults(content: string, types: string[], id: string, enabled: boolean): string {
  const newline = content.includes('\r\n') ? '\r\n' : '\n'
  const lines = content.split(/\r?\n/)
  const header = lines.findIndex((line) => line.trim() === defaultsHeader)
  if (header < 0 && !enabled) return content
  const end = lines.findIndex((line, index) => index > header && line.trim().startsWith('['))
  const nextSection = end < 0 || header < 0 ? lines.length : end
  const pending = new Set(types)
  const defaults = header < 0 ? [] : lines.slice(header + 1, nextSection).flatMap((line) => {
    const entry = defaultEntry(line)
    if (!entry || !pending.delete(entry[0])) return [line]
    const [type, apps] = entry
    if (enabled && apps[0] === id) return [line]
    if (!enabled && apps[0] !== id) return [line]
    const remaining = apps.filter((app) => app !== id)
    if (enabled) remaining.unshift(id)
    return remaining.length ? [`${type}=${remaining.join(';')};`] : []
  })
  const added = enabled ? [...pending].map((type) => `${type}=${id};`) : []
  if (header < 0) {
    const prefix = lines.at(-1) === '' ? lines.slice(0, -1) : lines
    return [...prefix, defaultsHeader, ...added, ''].join(newline)
  }
  let insertAt = defaults.length
  while (insertAt > 0 && !defaults[insertAt - 1].trim()) insertAt--
  defaults.splice(insertAt, 0, ...added)
  return [...lines.slice(0, header + 1), ...defaults, ...lines.slice(nextSection)].join(newline)
}

export async function linuxDefaultEditor(enabled?: boolean): Promise<DefaultEditorState> {
  const configHome = userDir(process.env.XDG_CONFIG_HOME, '.config')
  const dataHome = userDir(process.env.XDG_DATA_HOME, '.local/share')
  const { id, types } = await desktopRegistration(dataHome)
  const desktops = [...new Set((process.env.XDG_CURRENT_DESKTOP ?? '').toLowerCase().split(':'))]
    .filter((name) => /^[a-z0-9_-]+$/.test(name))
  const config = join(configHome, 'mimeapps.list')
  const paths = [
    ...desktops.map((name) => join(configHome, `${name}-mimeapps.list`)),
    config,
    join(dataHome, 'applications', 'mimeapps.list')
  ]
  const files = await Promise.all(paths.map(async (path) => ({ path, content: await readOptional(path) })))
  if (enabled !== undefined) {
    // Prepend MarkFlow to the existing fallbacks so an opt-out restores the original order.
    const target = files.slice(0, desktops.length).find(({ content }) => content !== null)?.path ?? config
    for (const file of files) {
      if (enabled && file.path !== target) continue
      const before = file.content ?? ''
      const after = updateMimeDefaults(before, types, id, enabled)
      if (before === after) continue
      await writeAtomic(file.content === null ? file.path : await realpath(file.path), after)
    }
    return linuxDefaultEditor()
  }
  const defaults = files.map(({ content }) => readDefaults(content ?? ''))
  const selected = types.filter((type) => defaults.find((entries) => entries.has(type))?.get(type)?.[0] === id).length
  return { selected, total: types.length }
}
