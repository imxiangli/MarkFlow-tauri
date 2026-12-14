import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { linuxDefaultEditor, updateMimeDefaults } from '../src/main/linux-file-associations.ts'

test('macOS bundle registers documents and folders as alternate handlers', { skip: process.platform !== 'darwin' }, async t => {
  const dir = await mkdtemp(join(tmpdir(), 'markflow-bundle-'))
  t.after(() => rm(dir, { recursive: true, force: true }))
  const config = JSON.parse(await readFile(new URL('../src-tauri/tauri.macos.conf.json', import.meta.url), 'utf8'))
  const [node, script] = config.build.beforeBundleCommand.split(' ')
  assert.equal(node, 'node')
  const associations = 'src/shared/file-associations.json'
  for (const file of [script, associations]) {
    await mkdir(dirname(join(dir, file)), { recursive: true })
    await copyFile(new URL('../' + file, import.meta.url), join(dir, file))
  }
  execFileSync(process.execPath, [script], { cwd: dir })
  const plist = join(dir, 'src-tauri', config.bundle.macOS.infoPlist)
  const info = JSON.parse(execFileSync('/usr/bin/plutil', ['-convert', 'json', '-o', '-', plist], { encoding: 'utf8' }))
  const { mac } = JSON.parse(await readFile(join(dir, associations), 'utf8'))
  const [editor, folder] = info.CFBundleDocumentTypes
  assert.equal(editor.CFBundleTypeRole, 'Editor')
  assert.equal(editor.LSHandlerRank, 'Alternate')
  assert.equal(folder.CFBundleTypeRole, 'Viewer')
  assert.equal(folder.LSHandlerRank, 'Alternate')
  assert.deepEqual(folder.LSItemContentTypes, ['public.folder'])
  for (const id of [...mac.types, 'public.text', 'public.source-code', 'public.script']) {
    assert.ok(editor.LSItemContentTypes.includes(id), id)
  }
  const markdown = { id: 'net.daringfireball.markdown', extensions: mac.markdownExtensions }
  for (const { id, extensions } of [markdown, ...mac.importedTypes]) {
    const type = info.UTImportedTypeDeclarations.find((item: { UTTypeIdentifier: string }) => item.UTTypeIdentifier === id)
    assert.ok(editor.LSItemContentTypes.includes(id), id)
    assert.deepEqual(type.UTTypeTagSpecification['public.filename-extension'], extensions, id)
  }
  const imported = mac.importedTypes.flatMap((type: { extensions: string[] }) => type.extensions)
  assert.deepEqual(editor.CFBundleTypeExtensions, [...mac.markdownExtensions, ...mac.extensions, ...imported])
})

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

test('Windows and Linux bundle registrations cover the shared types', async () => {
  const read = async (path: string) => JSON.parse(await readFile(new URL('../' + path, import.meta.url), 'utf8'))
  const { mac, linux } = await read('src/shared/file-associations.json')
  const windows = (await read('src-tauri/tauri.windows.conf.json')).bundle
  assert.equal(windows.fileAssociations, undefined)
  const hooks = await readFile(new URL('../src-tauri/' + windows.windows.nsis.installerHooks, import.meta.url), 'utf8')
  assert.match(hooks, /OpenWithProgids/)
  assert.match(hooks, /NSIS_HOOK_POSTUNINSTALL/)
  const extensions = [...hooks.matchAll(/!insertmacro \$\{ACTION\} (\w+)/g)].map(m => m[1])
  const desktop = (await read('src-tauri/tauri.linux.conf.json')).bundle.fileAssociations
  assert.deepEqual(extensions.sort(), [...mac.markdownExtensions, ...mac.extensions, 'ts',
    ...mac.importedTypes.flatMap((t: { extensions: string[] }) => t.extensions)].sort())
  assert.deepEqual(desktop.map((t: { mimeType: string }) => t.mimeType), linux)
  for (const [mime, ext] of [['application/toml', 'toml'], ['text/x-csharp', 'cs'], ['text/rust', 'rs']]) {
    assert.deepEqual(desktop.find((t: { mimeType: string }) => t.mimeType === mime).ext, [ext])
  }
})
