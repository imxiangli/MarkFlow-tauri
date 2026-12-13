import hljsCore from 'highlight.js/lib/core'

type LangModule = { default: (hljs: typeof hljsCore) => void }

const loaded = new Set<string>()
const loading = new Map<string, Promise<void>>()

/** Languages commonly used in docs; additional langs load on demand. */
const PRELOAD = new Set([
  'markdown',
  'plaintext',
  'javascript',
  'typescript',
  'json',
  'yaml',
  'xml',
  'html',
  'css',
  'bash',
  'shell',
  'python',
  'rust',
  'go',
  'java',
  'c',
  'cpp',
  'sql',
  'diff'
])

const ALIASES: Record<string, string> = {
  js: 'javascript',
  ts: 'typescript',
  yml: 'yaml',
  sh: 'bash',
  zsh: 'bash',
  md: 'markdown',
  text: 'plaintext',
  txt: 'plaintext'
}

function langId(lang: string): string {
  const id = lang.toLowerCase()
  return ALIASES[id] ?? id
}

async function loadLang(id: string): Promise<void> {
  if (loaded.has(id)) return
  let p = loading.get(id)
  if (!p) {
    p = import(`highlight.js/lib/languages/${id}`)
      .then((mod: LangModule) => {
        mod.default(hljsCore)
        loaded.add(id)
      })
      .catch(() => {
        /* unknown language */
      })
      .finally(() => loading.delete(id))
    loading.set(id, p)
  }
  await p
}

export async function preloadHighlightLanguages(): Promise<void> {
  await Promise.all([...PRELOAD].map((id) => loadLang(id)))
}

export async function highlightCode(code: string, lang: string | null): Promise<string> {
  const id = lang ? langId(lang) : ''
  if (id) await loadLang(id)
  if (id && hljsCore.getLanguage(id)) {
    try {
      return hljsCore.highlight(code, { language: id, ignoreIllegals: true }).value
    } catch {
      return ''
    }
  }
  return ''
}

export function highlightMarkdown(source: string): string {
  if (!loaded.has('markdown')) {
    void loadLang('markdown')
  }
  if (hljsCore.getLanguage('markdown')) {
    return hljsCore.highlight(source, { language: 'markdown', ignoreIllegals: true }).value
  }
  return ''
}

export { hljsCore as hljs }