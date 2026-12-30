import type { ReactNode } from "react"

const CITATION = /(\s*\[\d+(?:\s*,\s*\d+)*\])/g
/** The model sometimes cites things that have no number, like [Folder details]. */
const MADE_UP = /\s*\[[^\]\n]*\b(?:notes?|instructions?|folder details|excerpts?|this chat|memory|work and projects|plans and dates)\b[^\]\n]*\]/gi

/** Three or more numbers in a row only say that it is everywhere. One is enough to check it. */
const PILE = /(\s*\[\d+)(?:\s*,\s*\d+)?(?:\]\s*\[\d+|\s*,\s*\d+){2,}\]/g

export const withoutMadeUp = (text: string) => text.replace(MADE_UP, "").replace(PILE, "$1]")

export const fileName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path

const numbersIn = (mark: string, sources: number) =>
  (mark.match(/\d+/g) ?? []).map(Number).filter((n) => n >= 1 && n <= sources)

/** The positions of the sources an answer names, in the order it names them. */
export function citedSources(text: string, sources: number): number[] {
  const marks = text.match(CITATION) ?? []
  return [...new Set(marks.flatMap((mark) => numbersIn(mark, sources).map((n) => n - 1)))]
}

/** Turns [1] and [1, 2] into buttons that open the matching source, counted in the order they are named. */
export function withCitations(text: string, sources: number, open: (index: number) => void): ReactNode[] {
  const cited = citedSources(text, sources)
  return text.split(CITATION).map((part, i) => {
    if (i % 2 === 0) return part
    const numbers = numbersIn(part, sources)
    // Not one of our sources, so it belongs to the text itself
    if (!numbers.length) return part
    return numbers.map((n) => (
      <button key={`${i}-${n}`} className="cite" onClick={() => open(n - 1)} aria-label={`Open source ${cited.indexOf(n - 1) + 1}`}>
        {cited.indexOf(n - 1) + 1}
      </button>
    ))
  })
}

/** For pasting somewhere else, where the numbers mean nothing. */
export const withoutCitations = (text: string) => text.replace(CITATION, "")

/** Big models write Markdown, which means nothing here. Code stays as it is. */
export const plain = (text: string) =>
  text
    .split("```")
    .map((part, i) =>
      i % 2
        ? part.replace(/^\w*\n/, "")
        : part
            .replace(/^#{1,6} +/gm, "")
            .replace(/\*\*([^*\n]+)\*\*/g, "$1")
            .replace(/^( *)\* +/gm, "$1- ")
            .replace(/`([^`\n]+)`/g, "$1"),
    )
    .join("")
