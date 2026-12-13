/**
 * Large-file mode: raw bytes arrive in chunks and are decoded directly into editor
 * lines without creating a second copy of the document. Saving
 * streams the lines back in chunks.
 */
import { Text } from '@codemirror/state'
import type { LineEnding, MarkFlowAPI, TextEncoding } from '@shared/types'
import { EolNormalizer } from '../../../shared/lineEndings.ts'

const DECODER_LABELS: Partial<Record<TextEncoding, string>> = {
  utf8bom: 'utf-8',
  utf16le: 'utf-16le',
  utf16be: 'utf-16be'
}

/** Documents loaded for tabs whose editor state hasn't been created yet. */
export const largeDocs = new Map<string, Text>()

export interface LoadedLarge {
  doc: Text
  encoding: TextEncoding
  eol: LineEnding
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
  api: Pick<MarkFlowAPI, 'largeOpen' | 'largeRead' | 'largeClose'> = window.mf
): Promise<LoadedLarge | null> {
  const start = await api.largeOpen(path, encoding)
  let read = 0
  try {
    const decoder = new TextDecoder(DECODER_LABELS[start.encoding] ?? start.encoding)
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
      const text = decoder.decode(bytes, { stream: read < start.size })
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
    return { doc: Text.of(lines), encoding: start.encoding, eol: eol.eol }
  } finally {
    // The native reader releases the session on its final chunk.
    if (!read || read < start.size) await api.largeClose(start.id)
  }
}

const WRITE_CHUNK = 4 * 1024 * 1024

/** Write a document to disk in chunks (encoding / line endings applied by the main process). */
export async function saveLargeDoc(doc: Text, path: string, encoding: TextEncoding, eol: LineEnding): Promise<{ mtime: number }> {
  const api = window.mf
  const id = await api.largeWriteBegin(path, { encoding, eol })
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
