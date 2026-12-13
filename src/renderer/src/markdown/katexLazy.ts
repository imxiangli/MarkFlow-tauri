import type katexType from 'katex'

let katexMod: typeof katexType | null = null
let loading: Promise<typeof katexType> | null = null

export async function ensureKatex(): Promise<typeof katexType> {
  if (katexMod) return katexMod
  if (!loading) {
    loading = import('katex').then(async (mod) => {
      const k = mod.default
      await import('katex/contrib/mhchem')
      katexMod = k
      return k
    })
  }
  return loading
}

export function katexOrNull(): typeof katexType | null {
  return katexMod
}