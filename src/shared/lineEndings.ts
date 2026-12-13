import type { LineEnding } from './types.ts'

/** Turns CR / CRLF into LF across chunk boundaries, and notes which ending the file uses. */
export class EolNormalizer {
  private pendingCR = false
  private crlf = 0
  private lf = 0
  private counted = 0

  push(text: string): string {
    let s = this.pendingCR ? '\r' + text : text
    this.pendingCR = s.endsWith('\r')
    if (this.pendingCR) s = s.slice(0, -1)
    // The first few MB decide whether the file uses CRLF.
    if (this.counted < 8 * 1024 * 1024) {
      this.counted += s.length
      for (let i = s.indexOf('\n'); i >= 0; i = s.indexOf('\n', i + 1)) {
        if (s.charCodeAt(i - 1) === 13) this.crlf++
        else this.lf++
      }
    }
    return s.includes('\r') ? s.replace(/\r\n?/g, '\n') : s
  }

  end(): string {
    const tail = this.pendingCR ? '\n' : ''
    this.pendingCR = false
    return tail
  }

  get eol(): LineEnding {
    return this.crlf > this.lf ? 'crlf' : 'lf'
  }
}
