/**
 * Finds the source of one run of text (a paragraph, heading, tight list item or table cell) so
 * it can be edited in place in reading mode. Pure functions, unit tested in Node. Anything that
 * can't be located exactly returns null: the caller then leaves the page alone.
 */
import type { BlockRange } from './blocks.ts'

export interface InlineTarget {
  /** Source lines the text lives on. */
  range: BlockRange
  /** The text without list markers, quote prefixes, heading marks or cell borders. */
  text: string
  /** Rebuilds the source lines around the edited text. */
  wrap: (text: string) => string
}

interface TokenLike {
  type: string
  tag: string
  nesting: number
  hidden: boolean
  map: [number, number] | null
  content: string
}

/** `tag` is the rendered element (p, h1…h6, li) and `line` its data-line. */
export function locateInline(tokens: TokenLike[], lines: string[], tag: string, line: number): InlineTarget | null {
  for (let i = 0; i < tokens.length; i++) {
    const open = tokens[i]
    if (open.nesting !== 1 || open.hidden || open.tag !== tag || open.map?.[0] !== line) continue
    let inline = tokens[i + 1]
    if (tag === 'li') {
      // Loose items hold real <p> elements, which are targets of their own.
      if (inline?.type !== 'paragraph_open' || !inline.hidden) continue
      inline = tokens[i + 2]
    }
    if (inline?.type !== 'inline') continue
    // The checkbox of a task item is drawn separately and isn't part of its text.
    const item = tag === 'li' || (tag === 'p' && tokens[i - 1]?.type === 'list_item_open')
    const text = item ? inline.content.replace(/^\[[ xX]\][ \t]+/, '') : inline.content
    return splitLines(text, inline.map?.[0] ?? line, lines, /^h[1-6]$/.test(tag))
  }
  return null
}

function splitLines(text: string, start: number, lines: string[], heading: boolean): InlineTarget | null {
  const parts = text.split('\n')
  const prefixes: string[] = []
  let suffix = ''
  for (let i = 0; i < parts.length; i++) {
    const src = lines[start + i]
    if (src === undefined) return null
    const at = src.lastIndexOf(parts[i])
    if (at < 0) return null
    const rest = src.slice(at + parts[i].length)
    if (rest.trim() && !(heading && /^\s+#+\s*$/.test(rest))) return null
    prefixes.push(src.slice(0, at))
    if (i === parts.length - 1) suffix = rest
  }
  return {
    range: { start, end: start + parts.length },
    text,
    wrap: (next) =>
      next
        .split('\n')
        .map((l, i) => (prefixes[i] ?? prefixes[prefixes.length - 1]) + l)
        .join('\n') + suffix
  }
}

/** Cell `col` of the table row on source line `line`. */
export function locateCell(lines: string[], line: number, col: number): InlineTarget | null {
  const src = lines[line]
  if (src === undefined) return null
  let from = /^(?:[ \t]*>)*[ \t]*/.exec(src)![0].length
  // A table that starts on a list marker's line: the marker isn't part of the first cell.
  if (/^(?:[-*+]|\d+[.)])\s/.test(src.slice(from))) return null
  if (src[from] === '|') from++
  let to = from
  for (let c = 0; ; c++) {
    to = from
    while (to < src.length && src[to] !== '|') to += src[to] === '\\' ? 2 : 1
    to = Math.min(to, src.length)
    if (c === col) break
    if (to >= src.length) return null
    from = to + 1
  }
  // Nothing after the closing border: the row is shorter than the table.
  if (from >= src.length) return null
  const raw = src.slice(from, to)
  const text = raw.trim()
  const start = from + (text ? raw.indexOf(text) : Math.min(1, raw.length))
  const before = src.slice(0, start)
  const after = src.slice(start + text.length)
  return {
    range: { start: line, end: line + 1 },
    text,
    wrap: (next) => {
      // A bare pipe would split the cell; a trailing backslash would escape its border.
      const cell = next.trim().replace(/\\[\s\S]|\|/g, (m) => (m === '|' ? '\\|' : m))
      return before + cell + (cell.endsWith('\\') && after.startsWith('|') ? ' ' : '') + after
    }
  }
}
