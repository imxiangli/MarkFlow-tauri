import { invoke } from '@tauri-apps/api/core'
import { extOf } from '@shared/constants'

const MIME: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  bmp: 'image/bmp',
  svg: 'image/svg+xml',
  ico: 'image/x-icon',
  avif: 'image/avif',
  mp4: 'video/mp4',
  webm: 'video/webm',
  mp3: 'audio/mpeg',
  wav: 'audio/wav'
}

/** Local path -> blob URL, for media the custom protocol failed to serve (e.g. blocked by WebView2). */
const blobs = new Map<string, string>()
const pending = new Map<string, Promise<string | null>>()

export function cachedBlobUrl(path: string): string | undefined {
  return blobs.get(path)
}

async function load(path: string): Promise<string | null> {
  const hit = blobs.get(path)
  if (hit) return hit
  let task = pending.get(path)
  if (!task) {
    task = invoke<ArrayBuffer | number[]>('mf_read_binary', { path })
      .then((raw) => {
        const bytes = raw instanceof ArrayBuffer ? raw : new Uint8Array(raw).buffer
        const url = URL.createObjectURL(new Blob([bytes], { type: MIME[extOf(path)] ?? 'application/octet-stream' }))
        blobs.set(path, url)
        return url
      })
      .catch(() => null)
      .finally(() => pending.delete(path))
    pending.set(path, task)
  }
  return task
}

/** When a preview media element fails to load from its asset URL, read the file over IPC instead. */
export function installAssetFallback(root: HTMLElement): () => void {
  const onError = (e: Event) => {
    const el = e.target as HTMLElement | null
    if (!el || !('src' in el || el.tagName === 'VIDEO')) return
    const attr = el.tagName === 'VIDEO' && el.getAttribute('data-mf-poster') && !el.getAttribute('data-mf-src') ? 'poster' : 'src'
    const path = el.getAttribute(`data-mf-${attr}`)
    if (!path || el.getAttribute('data-mf-fallback') === path) return
    el.setAttribute('data-mf-fallback', path)
    void load(path).then((url) => {
      if (url && el.isConnected) el.setAttribute(attr, url)
    })
  }
  root.addEventListener('error', onError, true)
  return () => root.removeEventListener('error', onError, true)
}
