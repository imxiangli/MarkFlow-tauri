// Unit tests for streaming large files (runs in Node):  npm run test:largefile
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import {
  EolNormalizer,
  compactSegments,
  abortLargeWrite,
  beginLargeWrite,
  endLargeWrite,
  openLargeRead,
  readLargeChunk,
  sampleEncoding,
  writeLargeChunk
} from '../src/main/largefile.ts'
import type { TextEncoding } from '../src/shared/types.ts'
import { LargeDecodeError, loadLargeDoc } from '../src/renderer/src/lib/largeFile.ts'

const iconv = createRequire(import.meta.url)('iconv-lite')

async function readAll(path: string, encoding?: TextEncoding) {
  const start = await openLargeRead(1, path, encoding)
  let lines: string[] = []
  let chunks = 0
  let restarted: TextEncoding | undefined
  for (;;) {
    const c = await readLargeChunk(start.id)
    if (c.restart) {
      restarted = c.restart
      lines = []
      continue
    }
    for (const seg of c.segments) lines.push(...seg.split('\n'))
    chunks++
    if (c.done) return { text: lines.join('\n'), eol: c.eol, encoding: restarted ?? start.encoding, chunks }
  }
}

test('CR / CRLF split across chunks', () => {
  const n = new EolNormalizer()
  const out = n.push('a\r') + n.push('\nb\r') + n.push('c\r\n') + n.push('d\r') + n.end()
  assert.equal(out, 'a\nb\nc\nd\n')
  assert.equal(n.eol, 'crlf')
})

test('lines are grouped into compact Latin-1 runs and wide runs', () => {
  const text = 'ascii 1\nascii 2\n中文行\ncafé\n\nend'
  const parts = compactSegments(text)
  assert.deepEqual(parts, ['ascii 1\nascii 2', '中文行', 'café\n\nend'])
  assert.deepEqual(parts.flatMap((p) => p.split('\n')), text.split('\n'))
  assert.deepEqual(compactSegments(''), [''])
  assert.deepEqual(compactSegments('中\n'), ['中', ''])
})

test('encoding from a sample cut in the middle of a character', () => {
  const bytes = Buffer.from('中文'.repeat(10), 'utf8')
  assert.equal(sampleEncoding(bytes.subarray(0, bytes.length - 1)), 'utf8', 'truncated last character is fine')
  assert.equal(sampleEncoding(iconv.encode('中文内容', 'gb18030')), 'gb18030')
  assert.equal(sampleEncoding(Buffer.from([0xff, 0xfe, 0x41, 0x00])), 'utf16le')
})

test('a 10 MB UTF-8 / CRLF file streams back exactly (characters cut by chunk edges)', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'mf-large-'))
  try {
    // 3-byte characters and CRLF everywhere, so 4 MB chunk edges fall inside them.
    const line = "INSERT INTO `t` VALUES (1, '公司名称', 'ünïcödé');"
    const lines = Array.from({ length: 160000 }, (_, i) => `${line} -- ${i}`)
    writeFileSync(join(dir, 'dump.sql'), lines.join('\r\n') + '\r\n')
    const r = await readAll(join(dir, 'dump.sql'))
    assert.ok(r.chunks >= 3, `read in ${r.chunks} chunks`)
    assert.equal(r.encoding, 'utf8')
    assert.equal(r.eol, 'crlf')
    assert.equal(r.text, lines.join('\n') + '\n')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('a file that stops being UTF-8 after the sample is reread in a legacy encoding', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'mf-large-'))
  try {
    const ascii = 'plain ascii line\n'.repeat(80000) // > 1 MB sample
    const tail = iconv.encode('最后是 GB18030 编码的中文\n', 'gb18030')
    writeFileSync(join(dir, 'mixed.txt'), Buffer.concat([Buffer.from(ascii), tail]))
    const r = await readAll(join(dir, 'mixed.txt'))
    assert.equal(r.encoding, 'gb18030')
    assert.ok(r.text.endsWith('最后是 GB18030 编码的中文\n'))
    assert.equal(r.text.length, ascii.length + '最后是 GB18030 编码的中文\n'.length)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('chunked writes keep encoding and line endings, replacing the file at the end', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'mf-large-'))
  const path = join(dir, 'out.txt')
  try {
    writeFileSync(path, 'old')
    const id = await beginLargeWrite(1, path, 'gb18030', 'crlf')
    await writeLargeChunk(id, '第一行\n第二行')
    assert.equal(readFileSync(path, 'utf8'), 'old', 'original untouched until the end')
    await writeLargeChunk(id, '\n第三行\n')
    await endLargeWrite(id)
    assert.ok(readFileSync(path).equals(iconv.encode('第一行\r\n第二行\r\n第三行\r\n', 'gb18030')))
    assert.deepEqual(readdirSync(dir), ['out.txt'], 'no temporary file left behind')

    const bomId = await beginLargeWrite(1, path, 'utf8bom', 'lf')
    await writeLargeChunk(bomId, 'x')
    await endLargeWrite(bomId)
    assert.deepEqual([...readFileSync(path)], [0xef, 0xbb, 0xbf, 0x78])
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('characters the encoding cannot hold abort the write and keep the original', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'mf-large-'))
  const path = join(dir, 'latin.txt')
  try {
    writeFileSync(path, 'original')
    const id = await beginLargeWrite(1, path, 'windows-1252', 'lf')
    await writeLargeChunk(id, 'café\n')
    await assert.rejects(writeLargeChunk(id, '中文'), /EENCODE:windows-1252/)
    await abortLargeWrite(id)
    assert.equal(readFileSync(path, 'utf8'), 'original')
    assert.deepEqual(readdirSync(dir), ['latin.txt'])
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test('Tauri byte chunks preserve real SQL lines, empty lines, final newline and multibyte characters', async () => {
  const cases: [string, TextEncoding, number][] = [
    ["INSERT INTO t VALUES ('中文😀');\nINSERT INTO t VALUES (2);\n", 'utf8', 1],
    ['a\r\n\r\nb\r\n', 'utf8bom', 2],
    ['第一行\r\n第二行', 'utf16le', 3],
    ['第一行\r\n第二行\r\n', 'utf16be', 5],
    ['中文\n\n文本\r', 'gb18030', 1],
    ['a'.repeat(100_000) + '\nb\nc', 'utf8', 1024],
    ['', 'utf8', 1]
  ]
  for (const [text, encoding, block] of cases) {
    const bytes = encoding === 'utf8bom' ? Buffer.from('\ufeff' + text) : iconv.encode(text, encoding)
    let offset = 0
    const version = { stamp: 'opened', hash: null }
    const api = {
      largeOpen: async () => ({ id: 'test', size: bytes.length, encoding, version }),
      largeRead: async () => {
        const part = bytes.subarray(offset, offset + block)
        offset += part.length
        return Uint8Array.from(part).buffer
      },
      largeClose: async () => {}
    }
    const result = await loadLargeDoc('dump.sql', undefined, () => {}, () => true, api)
    const expected = text.replace(/\r\n?/g, '\n')
    assert.ok(result)
    assert.deepEqual(result.version, version)
    assert.equal(result.doc.lines, expected.split('\n').length)
    assert.equal(result.doc.toString(), expected)
    assert.equal(result.eol, text.includes('\r\n') ? 'crlf' : 'lf')
  }
})

test('a cancelled or failed Tauri read releases its session', async () => {
  const closed: string[] = []
  const api = {
    largeOpen: async () => ({ id: 'session', size: 10, encoding: 'utf8' as const, version: { stamp: 'opened', hash: null } }),
    largeRead: async () => { throw new Error('read failed') },
    largeClose: async (id: string) => { closed.push(id) }
  }
  assert.equal(await loadLargeDoc('a.sql', undefined, () => {}, () => false, api), null)
  await assert.rejects(loadLargeDoc('a.sql', undefined, () => {}, () => true, api), /read failed/)
  assert.deepEqual(closed, ['session', 'session'])
})

// Simulate the Tauri reader, which closes a session on delivery of its last byte.
function byteReader(bytes: Buffer, block: number, guess: TextEncoding = 'utf8') {
  const opens: TextEncoding[] = []
  const active = new Map<string, number>()
  const version = { stamp: 'original', hash: null }
  const api = {
    largeOpen: async (_path: string, encoding?: TextEncoding) => {
      assert.equal(active.size, 0, 'release the previous reader before restarting')
      opens.push(encoding ?? guess)
      const id = String(opens.length)
      active.set(id, 0)
      return { id, size: bytes.length, encoding: encoding ?? guess, version }
    },
    largeRead: async (id: string) => {
      const offset = active.get(id)
      assert.ok(offset !== undefined)
      const part = bytes.subarray(offset, offset + block)
      if (offset + part.length === bytes.length) active.delete(id)
      else active.set(id, offset + part.length)
      return Uint8Array.from(part).buffer
    },
    largeClose: async (id: string) => { active.delete(id) }
  }
  return { api, opens, active, version }
}

test('Tauri restarts from byte zero for GBK after 17 MiB of ASCII', async () => {
  const prefix = ('a'.repeat(1022) + '\r\n').repeat(17 * 1024)
  const tail = '中文测试，最后一行！\r\n'
  const bytes = Buffer.concat([Buffer.from(prefix), iconv.encode(tail, 'gbk')])
  const { api, opens, active, version } = byteReader(bytes, 4 * 1024 * 1024)
  const progress: number[] = []
  const result = await loadLargeDoc('late.txt', undefined, (n) => progress.push(n), () => true, api)
  assert.deepEqual(opens, ['utf8', 'gb18030'])
  assert.equal(active.size, 0)
  assert.ok(result)
  assert.equal(result.encoding, 'gb18030')
  assert.deepEqual(result.version, version)
  assert.equal(result.eol, 'crlf')
  assert.equal(result.doc.lines, 17 * 1024 + 2)
  assert.ok(result.doc.toString() === (prefix + tail).replaceAll('\r\n', '\n'))
  assert.equal(progress.at(-1), 1)
})

test('Tauri retries a split GBK character and resets partial lines and CRLF state', async () => {
  const text = 'a\r\nb\r\n中文\r\n\r\n末行'
  // The first byte of 中 (D6) can also begin a UTF-8 character.
  const { api, opens, active } = byteReader(iconv.encode(text, 'gbk'), 7)
  const result = await loadLargeDoc('split.txt', undefined, () => {}, () => true, api)
  assert.equal(result?.doc.toString(), text.replaceAll('\r\n', '\n'))
  assert.equal(result?.eol, 'crlf')
  assert.deepEqual(opens, ['utf8', 'gb18030'])
  assert.equal(active.size, 0)
})

test('Tauri keeps a literal U+FFFD and valid UTF-8 characters split between chunks', async () => {
  const text = '中文🙂\uFFFD\n'
  const { api, opens } = byteReader(Buffer.from(text), 1)
  const result = await loadLargeDoc('valid.txt', undefined, () => {}, () => true, api)
  assert.equal(result?.doc.toString(), text)
  assert.deepEqual(opens, ['utf8'])
})

test('Tauri respects a forced encoding and a BOM instead of switching on invalid bytes', async () => {
  for (const encoding of ['utf8', 'utf8bom'] as const) {
    const bom = encoding === 'utf8bom' ? Buffer.from('\ufeff') : Buffer.alloc(0)
    const data = Buffer.concat([bom, iconv.encode('中文数据', 'gbk')])
    const { api, opens, active } = byteReader(data, 3, encoding)
    const forced = encoding === 'utf8' ? encoding : undefined
    await assert.rejects(loadLargeDoc('explicit', forced, () => {}, () => true, api), LargeDecodeError)
    assert.deepEqual(opens, [encoding])
    assert.equal(active.size, 0)
  }
})

test('Tauri discards both passes if the file changes before reopening', async () => {
  const { api, opens, active } = byteReader(iconv.encode('中文数据', 'gbk'), 2)
  const open = api.largeOpen
  api.largeOpen = async (path, encoding) => {
    const start = await open(path, encoding)
    return encoding ? { ...start, version: { stamp: 'replacement', hash: null } } : start
  }
  await assert.rejects(loadLargeDoc('changed', undefined, () => {}, () => true, api), /ECONFLICT/)
  assert.deepEqual(opens, ['utf8', 'gb18030'])
  assert.equal(active.size, 0)
})

test('Tauri closes an early failed pass and can cancel before opening another', async () => {
  const { api, opens, active } = byteReader(iconv.encode('中文数据', 'gbk'), 2)
  let alive = true
  const close = api.largeClose
  api.largeClose = async (id) => {
    await close(id)
    alive = false
  }
  assert.equal(await loadLargeDoc('closed', undefined, () => {}, () => alive, api), null)
  assert.deepEqual(opens, ['utf8'])
  assert.equal(active.size, 0)
})

test('Tauri treats an incomplete last character as an error only at EOF', async () => {
  const { api, opens, active } = byteReader(Buffer.from([0x61, 0x62, 0xe9]), 1)
  const result = await loadLargeDoc('latin.txt', undefined, () => {}, () => true, api)
  assert.equal(result?.encoding, 'windows-1252')
  assert.equal(result?.doc.toString(), 'abé')
  assert.equal(new Set(opens).size, opens.length)
  assert.equal(active.size, 0)
})
