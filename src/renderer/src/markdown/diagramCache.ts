/** Bound both the number of rendered diagrams and the size of their SVG strings. */
export class DiagramCache {
  private readonly entries = new Map<string, string>()
  private bytes = 0
  private readonly maxBytes: number
  private readonly maxEntries: number

  constructor(maxBytes = 8 * 1024 * 1024, maxEntries = 300) {
    this.maxBytes = maxBytes
    this.maxEntries = maxEntries
  }

  get(key: string): string | undefined {
    const value = this.entries.get(key)
    if (value !== undefined) {
      this.entries.delete(key)
      this.entries.set(key, value)
    }
    return value
  }

  set(key: string, value: string): void {
    // Count UTF-16 code units conservatively, even when WebKit stores ASCII as 8-bit.
    const size = value.length * 2
    this.remove(key)
    if (size > this.maxBytes || this.maxEntries < 1) return
    this.entries.set(key, value)
    this.bytes += size
    while (this.entries.size > this.maxEntries || this.bytes > this.maxBytes) {
      this.remove(this.entries.keys().next().value!)
    }
  }

  private remove(key: string): void {
    const old = this.entries.get(key)
    if (old === undefined) return
    this.bytes -= old.length * 2
    this.entries.delete(key)
  }
}
