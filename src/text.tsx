import type { ReactNode } from "react"

const FILLER = new Set(
  "a about an and any are as at be by can did do does find for from get give had has have how i in is it its me my of on or our show tell that the their there this to was we were what when where which who whose why will with you your".split(" "),
)

export const fileName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path

function wordPattern(question: string) {
  const words = question
    .toLowerCase()
    .split(/[^\p{L}\p{N}\p{M}]+/u)
    .filter((w) => w.length > 1 && !FILLER.has(w))
  // Letters, digits and marks only, so nothing here needs escaping
  return words.length ? new RegExp(`(?<![\\p{L}\\p{N}])(${words.join("|")})`, "giu") : null
}

/** A short cut of the passage around the first word that matches, with matches in bold. */
export function snippet(text: string, question: string, length = 190): ReactNode {
  const flat = text.replace(/\s+/g, " ")
  const pattern = wordPattern(question)
  const first = pattern ? flat.search(pattern) : -1
  let start = first > 60 ? flat.indexOf(" ", first - 60) + 1 : 0
  if (start > first && first >= 0) start = first
  const cut = flat.slice(start, start + length)
  const parts = pattern ? cut.split(pattern) : [cut]
  return (
    <>
      {start > 0 && "… "}
      {parts.map((part, i) => (i % 2 ? <b key={i}>{part}</b> : part))}
      {start + length < flat.length && " …"}
    </>
  )
}

/** The position of the first source an answer names, or null. */
export function firstCitation(text: string, sources: number): number | null {
  const number = Number(text.match(/\[(\d+)(?:\s*,\s*\d+)*\]/)?.[1])
  return number >= 1 && number <= sources ? number - 1 : null
}

/** Turns [1] and [1, 2] into buttons that open the matching source. */
export function withCitations(text: string, sources: number, open: (index: number) => void): ReactNode[] {
  return text.split(/(\s*\[\d+(?:\s*,\s*\d+)*\])/g).map((part, i) => {
    if (i % 2 === 0) return part
    const numbers = (part.match(/\d+/g) ?? []).map(Number).filter((n) => n >= 1 && n <= sources)
    // Not one of our sources, so it belongs to the text itself
    if (!numbers.length) return part
    return numbers.map((n) => (
      <button key={`${i}-${n}`} className="cite" onClick={() => open(n - 1)} aria-label={`Open source ${n}`}>
        {n}
      </button>
    ))
  })
}
