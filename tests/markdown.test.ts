// Unit tests for the Markdown pipeline (pure, runs in Node):  npm run test:md
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { getMarkdown, renderMarkdown, slugify, validateLink } from '../src/renderer/src/markdown/md.ts'
import { ensureKatex, mathOrNull, needsMath } from '../src/renderer/src/markdown/katexLazy.ts'
import { DiagramCache } from '../src/renderer/src/markdown/diagramCache.ts'
import { countWords } from '../src/renderer/src/lib/wordCount.ts'
import { extractHeadings } from '../src/shared/headings.ts'
import { toggleTaskInSource } from '../src/renderer/src/editor/commands.ts'
import { appendBlock, blockRange, replaceLines } from '../src/renderer/src/lib/blocks.ts'

const html = (src: string) => renderMarkdown(src, 'zh-CN').html

await test('math loads once on demand and refreshes both cached Markdown parsers', async () => {
  for (const source of ['# Ordinary text', '~~~js\nlet x = 1\n~~~']) {
    assert.equal(needsMath(source), false)
    renderMarkdown(source)
  }
  renderMarkdown('## Heading {#explicit}')
  renderMarkdown('# English', 'en')
  assert.equal(mathOrNull(), null)

  const formulas = [
    '$x$', '$$x$$', '~~~TeX\nx\n~~~', '```` math\nx\n````',
    '> ```latex\n> x\n> ```', '```katex\nx\n```', '~~~m&#97;th\nx\n~~~'
  ]
  for (const src of formulas) assert.equal(needsMath(src), true, src)
  const first = ensureKatex()
  assert.equal(ensureKatex(), first)
  await first
  for (const src of formulas) assert.match(html(src), /class="katex"/, src)
  assert.match(html('## Heading {#explicit}\n\n$x$'), /class="katex"/)
  assert.match(renderMarkdown('$x$', 'en').html, /class="katex"/)
})

test('plain Markdown matches the full attributes pipeline across syntax and locale changes', () => {
  for (const locale of ['en', 'zh-CN'] as const) {
    const full = getMarkdown(locale)
    for (const src of [
      '# One\n\n## One\n\n[TOC]\n\n- **a** and `code`\n- [x] task',
      '::: tip Read me\n> [!NOTE]\n> Body :smile:\n:::\n',
      'A[^a] and [[Page]]\n\n[^a]: footnote\n\n~~~js\nconst a = 1\n~~~',
      '# Custom {#custom}\n\n![image](a.png){width=200}',
      '# Title &#123;#name&#125;\n\n1. thing\n2. two',
      '| First | Second |\n|---|---|\n| foo | bar |',
      'A \uE000word\uE001'
    ]) {
      assert.equal(renderMarkdown(src, locale).html, full.render(src), src)
    }
  }
})

test('diagram cache evicts by byte budget and recency, and accounts for replacements', () => {
  const cache = new DiagramCache(10, 2)
  cache.set('a', 'aa')
  cache.set('b', 'bb')
  assert.equal(cache.get('a'), 'aa')
  cache.set('c', 'c')
  assert.equal(cache.get('b'), undefined)
  cache.set('c', '😀😀')
  assert.equal(cache.get('a'), undefined)
  cache.set('c', 'c')
  cache.set('d', 'dddd')
  cache.set('oversize', '123456')
  assert.equal(cache.get('oversize'), undefined)
  assert.equal(cache.get('c'), 'c')
  assert.equal(cache.get('d'), 'dddd')
})

test('status bar counts CJK, hyphenated words, whitespace and UTF-16 as before', () => {
  for (const text of ['', 'Hello世界! 你好', 'x中文y', '42\tWi-Fi abc’s café\r\n', '日あ 가\u3000😃', 'a-b--c'.repeat(1000)]) {
    const cjk = /[぀-ヿ㐀-䶿一-鿿豈-﫿가-힯]/g
    const latin = /[A-Za-z0-9À-ɏ]+(?:['’-][A-Za-z0-9À-ɏ]+)*/g
    assert.deepEqual(countWords(text), {
      words: (text.match(cjk)?.length ?? 0) + (text.replace(cjk, ' ').match(latin)?.length ?? 0),
      chars: text.replace(/\s/g, '').length
    })
  }
})

test('CommonMark basics and source line attributes', () => {
  const out = html('# Title\n\nPara *em* **strong**\n\n> quote\n\n1. one\n2. two\n')
  assert.match(out, /<h1 id="title" data-line="0" data-block-start="0">/)
  assert.match(out, /<em>em<\/em> <strong>strong<\/strong>/)
  assert.match(out, /<blockquote data-line="4" data-block-start="4">/)
  assert.match(out, /<ol data-line="6" data-block-start="6">/)
  // nested blocks carry data-line only
  assert.match(out, /<li data-line="6">/)
})

test('GFM: tables, strikethrough, autolinks, task lists', () => {
  const out = html('| a | b |\n|:-|-:|\n| 1 | 2 |\n\n~~del~~ https://example.com\n\n- [ ] todo\n- [x] done\n')
  assert.match(out, /<div class="mf-table-wrap" data-line="0" data-block-start="0"><table data-line="0">/)
  assert.match(out, /<th style="text-align:left">a<\/th>/)
  assert.match(out, /<s>del<\/s>/)
  assert.match(out, /<a href="https:\/\/example.com">/)
  assert.match(out, /<ul class="contains-task-list"/)
  assert.match(out, /data-task-line="6">todo/)
  assert.match(out, /data-task-line="7" checked>done/)
})

test('extensions: footnotes, sub/sup, mark, ins, abbr, deflist, emoji', () => {
  const out = html('A[^1] H~2~O x^2^ ==m== ++i++ :smile: HTML\n\n*[HTML]: Hyper Text\n\nTerm\n: Def\n\n[^1]: Note\n')
  for (const re of [/footnote-ref/, /<sub>2<\/sub>/, /<sup>2<\/sup>/, /<mark>m<\/mark>/, /<ins>i<\/ins>/, /😄/, /<abbr title="Hyper Text">HTML<\/abbr>/, /<dl/, /<dd/]) {
    assert.match(out, re)
  }
})

test('math: inline, block and mhchem', () => {
  const out = html('$E=mc^2$\n\n$$\n\\int x\n$$\n\n```math\n\\ce{H2O}\n```\n')
  assert.equal((out.match(/class="katex"/g) ?? []).length, 3)
  assert.match(out, /class="mf-math-block" data-line="2"/)
  assert.doesNotMatch(out, /mf-error|katex-error/)
})

test('diagram fences become placeholders', () => {
  const out = html('```mermaid\ngraph TD; A-->B\n```\n\n```dot\ndigraph{a->b}\n```\n')
  assert.match(out, /data-kind="mermaid"/)
  assert.match(out, /data-kind="graphviz"/)
  assert.match(out, /A--&gt;B/)
})

test('alerts, containers, TOC, front matter, wikilinks', () => {
  const src = '---\ntitle: T\ntags: [a, b]\n---\n\n# One\n\n[TOC]\n\n## Two\n\n> [!WARNING]\n> careful\n\n::: tip Hi\nbody\n:::\n\n[[Page|Alias]] ![[img.png|120]]\n'
  const r = renderMarkdown(src, 'en')
  assert.match(r.html, /mf-frontmatter/)
  assert.match(r.html, /<span class="mf-fm-tag">a<\/span>/)
  assert.match(r.html, /<nav class="mf-toc" data-line="7" data-block-start="7">.*href="#one".*href="#two"/s)
  assert.deepEqual(r.blocks, [0, 5, 7, 9, 11, 14, 18])
  assert.match(r.html, /<div data-line="11" data-block-start="11" class="markdown-alert markdown-alert-warning">/)
  assert.match(r.html, /markdown-alert-warning/)
  assert.match(r.html, /mf-container-tip.*Hi/s)
  assert.match(r.html, /data-wikilink="Page">Alias</)
  assert.match(r.html, /<img src="img.png" alt="img.png" width="120" class="mf-embed">/)
  assert.deepEqual(
    r.headings.map((h) => [h.level, h.text, h.id, h.line]),
    [
      [1, 'One', 'one', 5],
      [2, 'Two', 'two', 9]
    ]
  )
})

test('attributes only consume real attribute lists', () => {
  const out = html('# Head {#custom .x}\n\nkeep {placeholder}\n\n![i](a.png){width=200}\n')
  assert.match(out, /<h1 id="custom" class="x"/)
  assert.match(out, /keep \{placeholder\}/)
  assert.match(out, /<img src="a.png" alt="i" width="200">/)
})

test('images accept SVG data URIs and file URLs; scripts stay blocked', () => {
  assert.match(html('![a](data:image/svg+xml;base64,PHN2Zz4=)'), /<img src="data:image\/svg\+xml;base64,PHN2Zz4=" alt="a">/)
  assert.match(html('![b](file:///tmp/x.png)'), /<img src="file:\/\/\/tmp\/x.png" alt="b">/)
  assert.equal(validateLink('data:image/png;base64,AAAA'), true)
  assert.equal(validateLink('javascript:alert(1)'), false)
  assert.equal(validateLink('VBScript:x'), false)
  assert.equal(validateLink('data:text/html,<script>'), false)
  assert.doesNotMatch(html('[x](javascript:alert(1))'), /href=/)
})

test('slugify keeps CJK and drops punctuation', () => {
  assert.equal(slugify('Hello, World!'), 'hello-world')
  assert.equal(slugify('中文 标题（二）'), '中文-标题二')
})

test('toggleTaskInSource flips the right checkbox', () => {
  const src = '- [ ] a\n  - [x] b\n> - [ ] c\n1. [ ] d'
  assert.equal(toggleTaskInSource(src, 0), '- [x] a\n  - [x] b\n> - [ ] c\n1. [ ] d')
  assert.equal(toggleTaskInSource(src, 1), '- [ ] a\n  - [ ] b\n> - [ ] c\n1. [ ] d')
  assert.equal(toggleTaskInSource(src, 2), '- [ ] a\n  - [x] b\n> - [x] c\n1. [ ] d')
  assert.equal(toggleTaskInSource(src, 3), '- [ ] a\n  - [x] b\n> - [ ] c\n1. [x] d')
  assert.equal(toggleTaskInSource('plain', 0), null)
})

test('block ranges, replacement and append', () => {
  const src = '# A\n\npara one\n[^1]: note\n\n\n- x\n- y\n\n'
  const { blocks } = renderMarkdown(src)
  const lines = src.split('\n')
  assert.deepEqual(blocks, [0, 2, 6])
  // footnote definition stays with the paragraph; trailing blank lines are excluded
  assert.deepEqual(blockRange(blocks, 2, lines), { start: 2, end: 4 })
  assert.deepEqual(blockRange(blocks, 6, lines), { start: 6, end: 8 })
  assert.equal(replaceLines(src, { start: 2, end: 4 }, 'new para\n[^1]: note'), '# A\n\nnew para\n[^1]: note\n\n\n- x\n- y\n\n')
  // emptying a block removes it together with the blank lines after it
  assert.equal(replaceLines(src, { start: 0, end: 1 }, ''), 'para one\n[^1]: note\n\n\n- x\n- y\n\n')
  assert.equal(appendBlock('# A\n\n', '## B'), '# A\n\n## B\n')
  assert.equal(appendBlock('', 'first'), 'first\n')
})

test('first and subsequent renders highlight common names and aliases synchronously', () => {
  for (const lang of ['javascript', 'js', 'typescript', 'ts', 'python', 'py']) {
    for (const name of ['initial', 'edited']) {
      const code = lang.startsWith('py') ? 'def ' + name + '(): pass' : 'const ' + name + ' = 1'
      const out = html('~~~' + lang + '\n' + code + '\n~~~')
      assert.match(out, /hljs-keyword/)
      assert.ok(out.includes(name))
    }
  }
  assert.match(html('~~~unknown-xyz\n<a>\n~~~'), /&lt;a&gt;/)
})

test('project scan and document headings share fence, metadata and setext examples', () => {
  const text = '---\n# yaml\n---\n# **A** [B](url) ###\n~~~\n# code\n~~~\n\n`标题`\n---'
  assert.deepEqual(extractHeadings(text), [
    { line: 3, level: 1, text: 'A B' },
    { line: 8, level: 2, text: '标题' }
  ])
})
