import type katexType from 'katex'
import type pluginType from '@vscode/markdown-it-katex'

type MathSupport = { katex: typeof katexType; plugin: typeof pluginType }
let loaded: MathSupport | null = null
let loading: Promise<MathSupport> | null = null

export function ensureKatex(): Promise<MathSupport> {
  // The plugin itself requires KaTeX, so both must stay behind the same lazy boundary.
  loading ??= Promise.all([import('katex'), import('@vscode/markdown-it-katex'), import('katex/contrib/mhchem')])
    .then(([katex, mod]) => {
      // The CommonJS plugin has an extra default export in Node.
      const plugin = (mod.default as { default?: typeof pluginType }).default ?? mod.default
      loaded = { katex: katex.default, plugin }
      return loaded
    })
    .catch((err) => {
      loading = null
      throw err
    })
  return loading
}

export function mathOrNull(): MathSupport | null {
  return loaded
}

/** A conservative check. Fence info strings can also contain character references. */
export function needsMath(src: string): boolean {
  return src.includes('$') || /(?:`{3}|~{3})\s*(?:math|latex|katex|tex|[a-z]{0,4}&)/i.test(src)
}
