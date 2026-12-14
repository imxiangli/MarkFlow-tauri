// Markdown rendering is synchronous, including the first frame.
import hljs from 'highlight.js/lib/common'

hljs.registerAliases(['zsh'], { languageName: 'bash' })

export function highlightCode(code: string, lang: string): string {
  if (!lang || !hljs.getLanguage(lang)) return ''
  try {
    return hljs.highlight(code, { language: lang, ignoreIllegals: true }).value
  } catch {
    return ''
  }
}

export function highlightMarkdown(source: string): string {
  return highlightCode(source, 'markdown')
}
