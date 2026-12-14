/**
 * Large-file mode: raw bytes arrive in chunks and are decoded directly into editor
 * lines without creating a second copy of the document. Saving
 * streams the lines back in chunks.
 */
import { Text } from '@codemirror/state'
import type { FileVersion, LargeReadStart, LineEnding, MarkFlowAPI, TextEncoding, WriteOptions, WriteResult } from '@shared/types'
import { EolNormalizer } from '../../../shared/lineEndings.ts'

const DECODER_LABELS: Partial<Record<TextEncoding, string>> = {
  utf8bom: 'utf-8',
  utf16le: 'utf-16le',
  utf16be: 'utf-16be'
}

// Same order as the native sample detector. Only guesses may be revised.
// A BOM or an explicit choice takes precedence over automatic detection.
const DETECTION_ORDER: readonly TextEncoding[] = ['utf8', 'gb18030', 'big5', 'shift_jis', 'euc-kr', 'windows-1252']
type Reader = Pick<MarkFlowAPI, 'largeOpen' | 'largeRead' | 'largeClose'>
type ReadStart = LargeReadStart & { version: FileVersion }

/** Documents loaded for tabs whose editor state hasn't been created yet. */
export const largeDocs = new Map<string, Text>()

export interface LoadedLarge {
  doc: Text
  version: FileVersion
  encoding: TextEncoding
  eol: LineEnding
}

export class LargeDecodeError extends Error {
  encoding: TextEncoding

  constructor(encoding: TextEncoding) {
    super(`Cannot decode file as ${encoding}`)
    this.encoding = encoding
  }
}

/**
 * Stream a file into a CodeMirror document. `onProgress` gets 0…1; returning false from
 * `keepGoing` (e.g. the tab was closed) cancels and resolves to null.
 */
export async function loadLargeDoc(
  path: string,
  encoding: TextEncoding | undefined,
  onProgress: (fraction: number) => void,
  keepGoing: () => boolean,
  api: Reader = window.mf
): Promise<LoadedLarge | null> {
  const first = await api.largeOpen(path, encoding)
  const guess = encoding === undefined ? DETECTION_ORDER.indexOf(first.encoding) : -1
  const alternatives = guess < 0 ? [] : DETECTION_ORDER.slice(guess + 1)
  let start = first
  for (;;) {
    try {
      return await readPass(api, start, first, onProgress, keepGoing)
    } catch (error) {
      if (!(error instanceof LargeDecodeError)) throw error
      const next = alternatives.shift()
      if (!next) throw error
      if (!keepGoing()) return null
      onProgress(0)
      start = await api.largeOpen(path, next)
    }
  }
}

// Each pass owns its decoder, partial line and EOL counts. Release the failed
// pass before opening another, including when a character straddles two chunks.
async function readPass(
  api: Reader,
  start: ReadStart,
  first: ReadStart,
  onProgress: (fraction: number) => void,
  keepGoing: () => boolean
): Promise<LoadedLarge | null> {
  let read = 0
  try {
    if (start.version.stamp !== first.version.stamp || start.size !== first.size) {
      throw new Error('ECONFLICT')
    }
    const decoder = new TextDecoder(DECODER_LABELS[start.encoding] ?? start.encoding, { fatal: true })
    const eol = new EolNormalizer()
    const lines = ['']
    let lastReport = performance.now()
    while (read < start.size) {
      if (!keepGoing()) return null
      const bytes = await api.largeRead(start.id)
      if (!keepGoing()) return null
      if (!bytes.byteLength) throw new Error('Unexpected end of file')
      read += bytes.byteLength
      // A block can end inside a character, a CRLF, or a line. Only actual
      // line breaks start a new CodeMirror line, including a final empty one.
      let text: string
      try {
        text = decoder.decode(bytes, { stream: read < start.size })
      } catch (error) {
        if (error instanceof TypeError) throw new LargeDecodeError(start.encoding)
        throw error
      }
      const parts = eol.push(text).split('\n')
      lines[lines.length - 1] += parts[0]
      for (let i = 1; i < parts.length; i++) lines.push(parts[i])

      const now = performance.now()
      if (read < start.size && now - lastReport > 80) {
        lastReport = now
        onProgress(read / start.size)
      }
    }
    if (eol.end()) lines.push('')
    onProgress(1)
    return { doc: Text.of(lines), version: start.version, encoding: start.encoding, eol: eol.eol }
  } finally {
    // The native reader releases the session on its final chunk.
    if (!read || read < start.size) await api.largeClose(start.id)
  }
}

const WRITE_CHUNK = 4 * 1024 * 1024

/** Write a document to disk in chunks (encoding / line endings applied by the main process). */
export async function saveLargeDoc(doc: Text, path: string, options: WriteOptions): Promise<WriteResult> {
  const api = window.mf
  const id = await api.largeWriteBegin(path, options)
  try {
    let batch: string[] = []
    let size = 0
    let first = true
    const flush = async () => {
      // Chunks end on line boundaries; every chunk after the first starts with the line break.
      await api.largeWriteChunk(id, (first ? '' : '\n') + batch.join('\n'))
      first = false
      batch = []
      size = 0
    }
    for (const line of doc.iterLines()) {
      batch.push(line)
      size += line.length + 1
      if (size >= WRITE_CHUNK) await flush()
    }
    if (batch.length || first) await flush()
    return await api.largeWriteEnd(id)
  } catch (e) {
    await api.largeWriteAbort(id)
    throw e
  }
}
