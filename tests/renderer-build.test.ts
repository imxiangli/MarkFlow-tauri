// Guard the production import graph: manual vendor chunks can silently undo import().
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { build } from 'vite'

test('Vite keeps language parsers and math support bundled but outside the startup graph', async () => {
  const output = await build({
    root: fileURLToPath(new URL('../', import.meta.url)),
    logLevel: 'error',
    build: { write: false }
  })
  const chunks = [output].flat().flatMap((result) => result.output.filter((file) => file.type === 'chunk'))
  const entry = chunks.find((chunk) => chunk.isEntry)
  assert.ok(entry)
  const startup = new Set([entry.fileName])
  for (const fileName of startup) {
    const chunk = chunks.find((c) => c.fileName === fileName)
    assert.ok(chunk, fileName)
    for (const dependency of chunk.imports) startup.add(dependency)
  }
  for (const pkg of ['@codemirror/legacy-modes', '@codemirror/lang-python', 'katex', '@vscode/markdown-it-katex']) {
    const owners = chunks.filter((chunk) =>
      chunk.moduleIds.some((id) => id.replaceAll('\\', '/').includes('/node_modules/' + pkg + '/') && /\.m?js$/.test(id))
    )
    assert.ok(owners.length, pkg + ' is missing')
    for (const chunk of owners) assert.ok(!startup.has(chunk.fileName), pkg + ' loaded at startup')
  }
})
