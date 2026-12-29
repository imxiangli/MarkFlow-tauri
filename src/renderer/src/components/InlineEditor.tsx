import { useEffect, useRef } from 'react'
import { EditorState, Prec, StateField, type Range } from '@codemirror/state'
import { Decoration, EditorView, WidgetType, keymap, type DecorationSet } from '@codemirror/view'
import { history } from '@codemirror/commands'
import { syntaxTree } from '@codemirror/language'
import { editorContextMenu } from '@/editor/contextMenu'
import { languageFor } from '@/editor/setup'
import { baseKeymap, sublimeKeymap } from '@/editor/keymap'

/** Everything is inherited from the rendered element, so the text doesn't move. */
const inheritTheme = EditorView.theme({
  '&': { color: 'inherit', backgroundColor: 'transparent' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'inherit', lineHeight: 'inherit', overflow: 'visible' },
  '.cm-content': { padding: '0', caretColor: 'var(--accent)' },
  '.cm-line': { padding: '0' }
})

/** Same elements as the rendered page, so markdown.css styles them identically. */
const TAGS: Record<string, string> = {
  StrongEmphasis: 'strong',
  Emphasis: 'em',
  Strikethrough: 's',
  InlineCode: 'code',
  Link: 'a',
  Subscript: 'sub',
  Superscript: 'sup'
}
const MARKS = new Set([
  'EmphasisMark',
  'StrikethroughMark',
  'CodeMark',
  'LinkMark',
  'LinkLabel',
  'LinkTitle',
  'URL',
  'SubscriptMark',
  'SuperscriptMark'
])

class SpaceWidget extends WidgetType {
  eq() {
    return true
  }
  toDOM() {
    const el = document.createElement('span')
    el.textContent = ' '
    return el
  }
}

const hide = Decoration.replace({})
const dim = Decoration.mark({ class: 'mf-inline-mark' })
const softBreak = Decoration.replace({ widget: new SpaceWidget() })

function decorate(state: EditorState, reveal: boolean): DecorationSet {
  const out: Range<Decoration>[] = []
  const { from: selFrom, to: selTo } = state.selection.main
  const touched = (from: number, to: number) => reveal && selFrom <= to && selTo >= from
  syntaxTree(state).iterate({
    enter: (node) => {
      if (node.name === 'Escape') {
        out.push((touched(node.from, node.to) ? dim : hide).range(node.from, node.from + 1))
        return
      }
      const tagName = TAGS[node.name]
      if (!tagName || node.from === node.to) return
      // "[x]" alone parses as a link, but renders as plain text unless it is defined.
      if (node.name === 'Link' && !node.node.getChild('URL') && !node.node.getChild('LinkLabel')) return
      out.push(Decoration.mark({ tagName }).range(node.from, node.to))
      const show = touched(node.from, node.to)
      let hiddenTo = node.from
      for (let c = node.node.firstChild; c; c = c.nextSibling) {
        if (!MARKS.has(c.name) || c.from === c.to) continue
        if (show) out.push(dim.range(c.from, c.to))
        else {
          // Include the space between a link's address and its title.
          const gap = node.name === 'Link' && hiddenTo > node.from + 1 && !state.sliceDoc(hiddenTo, c.from).trim()
          out.push(hide.range(gap ? hiddenTo : c.from, c.to))
        }
        hiddenTo = c.to
      }
    }
  })
  // Single newlines in a paragraph render as a space; hard breaks stay line breaks.
  for (let n = 1; n < state.doc.lines; n++) {
    const line = state.doc.line(n)
    if (!/(?: {2}|\\)$/.test(line.text)) out.push(softBreak.range(line.to, line.to + 1))
  }
  return Decoration.set(out, true)
}

/** Marks stay hidden until the caret moves or text changes: opening the editor changes nothing. */
const livePreview = StateField.define<{ reveal: boolean; deco: DecorationSet }>({
  create: (state) => ({ reveal: false, deco: decorate(state, false) }),
  update(value, tr) {
    const reveal = value.reveal || ((tr.docChanged || !!tr.selection) && !tr.isUserEvent('mf.init'))
    if (reveal === value.reveal && !tr.docChanged && !tr.selection && syntaxTree(tr.state) === syntaxTree(tr.startState)) return value
    return { reveal, deco: decorate(tr.state, reveal) }
  },
  provide: (f) => EditorView.decorations.from(f, (v) => v.deco)
})

export interface InlineHint {
  x: number
  y: number
  /** The word the double-click selected. */
  word: string
}

interface Props {
  initial: string
  hint: InlineHint
  onDone: (text: string | null) => void
  textRef: React.MutableRefObject<() => string>
}

/** Edits one run of text where it stands, looking like the rendered page. */
export function InlineEditor({ initial, hint, onDone, textRef }: Props) {
  const hostRef = useRef<HTMLSpanElement>(null)
  const doneRef = useRef(onDone)
  doneRef.current = onDone

  useEffect(() => {
    const finish = (view: EditorView) => {
      doneRef.current(view.state.doc.toString())
      return true
    }
    const view = new EditorView({
      parent: hostRef.current!,
      state: EditorState.create({
        doc: initial,
        extensions: [
          Prec.highest(
            keymap.of([
              { key: 'Enter', run: finish, shift: finish },
              { key: 'Mod-Enter', run: finish },
              { key: 'Escape', run: finish },
              { key: 'Tab', run: () => true, shift: () => true }
            ])
          ),
          // This is one run of text: pasted line breaks become spaces, commands can't add lines.
          EditorView.clipboardInputFilter.of((text) => text.trim().replace(/\s*[\r\n]+\s*/g, ' ')),
          EditorState.changeFilter.of((tr) => tr.newDoc.lines <= tr.startState.doc.lines),
          history(),
          EditorView.lineWrapping,
          EditorView.contentAttributes.of({ spellcheck: 'false', autocorrect: 'off', autocapitalize: 'off' }),
          languageFor('markdown'),
          livePreview,
          inheritTheme,
          editorContextMenu,
          sublimeKeymap(window.mf.platform),
          baseKeymap(window.mf.platform)
        ]
      })
    })
    textRef.current = () => view.state.doc.toString()
    const onFinish = () => finish(view)
    view.dom.addEventListener('mf-block-finish', onFinish)

    // The text sits where it was, so the click position still points at the same character.
    const pos = view.posAtCoords({ x: hint.x, y: hint.y }, false)
    const word = hint.word.trim()
    const at = word ? initial.lastIndexOf(word, pos) : -1
    const selected = at >= 0 && at + word.length >= pos
    view.dispatch({
      selection: selected ? { anchor: at, head: at + word.length } : { anchor: pos },
      userEvent: 'mf.init'
    })
    view.focus()
    return () => view.destroy()
    // The editor is created once per editing session.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  return <span className="mf-inline-editor" ref={hostRef} onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()} />
}
