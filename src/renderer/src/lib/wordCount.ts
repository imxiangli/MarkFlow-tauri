/** Scan in place so long documents don't allocate a match array and multiple full-size copies. */
export function countWords(text: string): { words: number; chars: number } {
  const word = /[぀-ヿ㐀-䶿一-鿿豈-﫿가-힯]|[A-Za-z0-9À-ɏ]+(?:['’-][A-Za-z0-9À-ɏ]+)*/g
  const whitespace = /\s/g
  let words = 0
  let chars = text.length
  while (word.test(text)) words++
  while (whitespace.test(text)) chars--
  return { words, chars }
}
