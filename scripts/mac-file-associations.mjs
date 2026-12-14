// Keep Finder and Dock declarations in sync with the default-editor settings.
import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const { mac } = JSON.parse(readFileSync(new URL('../src/shared/file-associations.json', import.meta.url), 'utf8'))
const extensions = [...mac.markdownExtensions, ...mac.extensions, ...mac.importedTypes.flatMap(t => t.extensions)]
const types = [...mac.types, ...mac.importedTypes.map(t => t.id), 'public.text', 'public.source-code', 'public.script']

const plist = {
  CFBundleDocumentTypes: [
    {
      CFBundleTypeName: 'Text and Source Documents',
      CFBundleTypeRole: 'Editor',
      LSHandlerRank: 'Alternate',
      CFBundleTypeExtensions: extensions,
      LSItemContentTypes: types
    },
    {
      CFBundleTypeName: 'Folder',
      CFBundleTypeRole: 'Viewer',
      LSHandlerRank: 'Alternate',
      LSItemContentTypes: ['public.folder']
    }
  ],
  UTImportedTypeDeclarations: [
    {
      UTTypeIdentifier: 'net.daringfireball.markdown',
      UTTypeDescription: 'Markdown Document',
      UTTypeConformsTo: ['public.plain-text'],
      UTTypeIconFile: 'icon.icns',
      UTTypeReferenceURL: 'https://daringfireball.net/projects/markdown/',
      UTTypeTagSpecification: {
        'public.filename-extension': mac.markdownExtensions,
        'public.mime-type': ['text/markdown', 'text/x-markdown']
      }
    },
    ...mac.importedTypes.map(({ id, name, extensions, conformsTo }) => ({
      UTTypeIdentifier: id,
      UTTypeDescription: name,
      UTTypeConformsTo: [conformsTo],
      UTTypeTagSpecification: { 'public.filename-extension': extensions }
    }))
  ]
}

const out = new URL('../src-tauri/gen/file-associations.plist', import.meta.url)
mkdirSync(new URL('.', out), { recursive: true })
execFileSync('/usr/bin/plutil', ['-convert', 'xml1', '-o', fileURLToPath(out), '-'], { input: JSON.stringify(plist) })
