// Unit tests for in-place text editing in reading mode:  npm run test:inline
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { locateCell, locateInline } from '../src/renderer/src/lib/inlineEdit.ts'
import { replaceLines } from '../src/renderer/src/lib/blocks.ts'
import { getMarkdown } from '../src/renderer/src/markdown/md.ts'

const locate = (src: string, tag: string, line: number) =>
  locateInline(getMarkdown('zh-CN').parse(src, {}), src.split('\n'), tag, line)

function edit(src: string, tag: string, line: number, from: string, to: string): string {
  const t = locate(src, tag, line)
  assert.ok(t)
  assert.equal(t.wrap(t.text), src.split('\n').slice(t.range.start, t.range.end).join('\n'))
  return replaceLines(src, t.range, t.wrap(t.text.replace(from, to)))
}

test('paragraphs and headings keep their surroundings', () => {
  assert.equal(edit('# T\n\na **b** c\n\nend', 'p', 2, 'b', 'x'), '# T\n\na **x** c\n\nend')
  assert.equal(edit('## one ##\n\ntext', 'h2', 0, 'one', 'two'), '## two ##\n\ntext')
  assert.equal(edit('one\n===', 'h1', 0, 'one', 'two'), 'two\n===')
  assert.equal(edit('---\na: 1\n---\n\ntext', 'p', 4, 'text', 'new'), '---\na: 1\n---\n\nnew')
})

test('list items: markers, tasks and nesting', () => {
  const src = '- [ ] one\n- two\n  1. deep\n     more'
  assert.equal(edit(src, 'li', 0, 'one', 'x'), src.replace('one', 'x'))
  assert.equal(locate(src, 'li', 0)?.text, 'one')
  assert.equal(locate('- [x] a\n\n- [ ] b', 'p', 2)?.text, 'b')
  assert.equal(edit(src, 'li', 1, 'two', 'x'), src.replace('two', 'x'))
  assert.equal(edit(src, 'li', 2, 'more', 'x'), src.replace('more', 'x'))
  assert.equal(edit('- a\n\n- b', 'p', 2, 'b', 'x'), '- a\n\n- x')
})

test('quote prefixes survive edits and joined lines', () => {
  assert.equal(edit('> a\n> b\n> c', 'p', 0, 'b', 'x'), '> a\n> x\n> c')
  assert.equal(edit('> a\n> b\n> c', 'p', 0, '\nb', ' b'), '> a b\n> c')
})

test('unknown positions are refused', () => {
  assert.equal(locate('text', 'p', 3), null)
  assert.equal(locate('text', 'li', 0), null)
})

test('table cells', () => {
  const lines = ['| a | b |', '|---|---|', '| x \\| y |  |', '> 1 | 2', '- | a | b |']
  const cell = (l: number, c: number) => locateCell(lines, l, c)
  assert.equal(cell(0, 1)?.text, 'b')
  assert.equal(cell(0, 1)?.wrap('p|q'), '| a | p\\|q |')
  assert.equal(cell(2, 0)?.text, 'x \\| y')
  assert.equal(cell(2, 0)?.wrap('x \\| z'), '| x \\| z |  |')
  assert.equal(cell(2, 1)?.wrap('new'), '| x \\| y | new |')
  assert.equal(cell(3, 0)?.wrap('9'), '> 9 | 2')
  assert.equal(cell(3, 1)?.wrap('9'), '> 1 | 9')
  assert.equal(cell(0, 2), null)
  assert.equal(cell(4, 0), null)
})
