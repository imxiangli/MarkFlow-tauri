import assert from 'node:assert/strict'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { linuxDefaultEditor, updateMimeDefaults } from '../src/main/linux-file-associations.ts'

test('Linux defaults preserve fallbacks, unrelated MIME types and other sections', () => {
  const original = [
    '[Default Applications]',
    'text/plain=gedit.desktop;kate.desktop;',
    'image/png=viewer.desktop;',
    '',
    '[Added Associations]',
    'application/json=code.desktop;',
    ''
  ].join('\n')
  const types = ['text/plain', 'application/json']
  const enabled = updateMimeDefaults(original, types, 'markflow.desktop', true)
  assert.match(enabled, /text\/plain=markflow\.desktop;gedit\.desktop;kate\.desktop;/)
  assert.match(enabled, /application\/json=markflow\.desktop;/)
  assert.equal(updateMimeDefaults(enabled, types, 'markflow.desktop', true), enabled)
  assert.equal(updateMimeDefaults(enabled, types, 'markflow.desktop', false), original)

  const changedExternally = enabled.replace('text/plain=markflow.desktop;', 'text/plain=mousepad.desktop;')
  assert.match(updateMimeDefaults(changedExternally, types, 'markflow.desktop', false), /text\/plain=mousepad\.desktop;gedit\.desktop;kate\.desktop;/)
})

test('Linux uses the registered desktop file and honors desktop-specific user preferences', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'markflow-file-associations-'))
  const config = join(directory, 'config')
  const data = join(directory, 'data')
  const values = {
    XDG_CONFIG_HOME: config,
    XDG_DATA_HOME: data,
    XDG_DATA_DIRS: join(directory, 'system'),
    XDG_CURRENT_DESKTOP: 'GNOME',
    APPIMAGE: undefined
  }
  const previous = Object.fromEntries(Object.keys(values).map((key) => [key, process.env[key]]))
  const desktopConfig = join(config, 'gnome-mimeapps.list')
  try {
    for (const [key, value] of Object.entries(values)) {
      if (value === undefined) delete process.env[key]
      else process.env[key] = value
    }
    await mkdir(config)
    await mkdir(join(data, 'applications'), { recursive: true })
    await writeFile(join(data, 'applications', 'markflow.desktop'),
      '[Desktop Entry]\nStartupWMClass=MarkFlow\nMimeType=text/plain;application/json;\n')
    await writeFile(join(config, 'mimeapps.list'), '[Added Associations]\ntext/plain=gedit.desktop;\n')
    const addsOnly = await readFile(join(config, 'mimeapps.list'), 'utf8')
    assert.match(updateMimeDefaults(addsOnly, ['text/plain'], 'markflow.desktop', true),
      /\[Default Applications\]\ntext\/plain=markflow\.desktop;/)

    const original = '[Default Applications]\ntext/plain=kate.desktop;\n'
    await writeFile(desktopConfig, original)
    assert.deepEqual(await linuxDefaultEditor(), { selected: 0, total: 2 })
    assert.deepEqual(await linuxDefaultEditor(true), { selected: 2, total: 2 })
    assert.equal(await readFile(join(config, 'mimeapps.list'), 'utf8'), addsOnly)
    assert.deepEqual(await linuxDefaultEditor(false), { selected: 0, total: 2 })
    assert.equal(await readFile(desktopConfig, 'utf8'), original)
  } finally {
    for (const [key, value] of Object.entries(previous)) {
      if (value === undefined) delete process.env[key]
      else process.env[key] = value
    }
    await rm(directory, { recursive: true, force: true })
  }
})
