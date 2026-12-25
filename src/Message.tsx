import { useState } from "react"
import * as api from "./api"
import type { Hit, Turn } from "./api"
import Pictures from "./Pictures"
import { citedSources, withCitations, withoutCitations, withoutMadeUp } from "./text"

export type Phase = "searching" | "loading" | "reading" | "writing" | "done" | "error"

const WAITING: Partial<Record<Phase, string>> = {
  searching: "Looking through your files",
  loading: "Waking up the AI",
  reading: "Reading",
}

const IS_PICTURE = /\.(png|jpe?g|webp|bmp|tiff?)$/i

/** The pictures an answer is about. */
const picturesOf = ({ answer, sources }: Turn) => [
  ...sources.filter((s) => s.shown),
  ...citedSources(withoutMadeUp(answer), sources.length).map((i) => sources[i]).filter((s) => IS_PICTURE.test(s.path)),
]

type Props = {
  turn: Turn
  /** The turn above, whose pictures are still on the screen */
  before?: Turn
  phase: Phase
  error?: string
  open: Hit | null
  onOpen: (hit: Hit) => void
  onGrow: () => void
}

export default function Message({ turn, before, phase, error, open, onOpen, onGrow }: Props) {
  const [copied, setCopied] = useState(false)
  const { sources } = turn
  const answer = withoutMadeUp(turn.answer)
  const named = citedSources(answer, sources.length)
  // Drafts carry no numbers, but what they say can still be checked
  const cited = named.length ? named : sources.flatMap((s, i) => (s.used ? [i] : []))
  const missed = phase === "done" && !cited.length && /couldn't find that/i.test(answer)

  const shown = sources.filter((s) => s.shown)
  const seen = before ? picturesOf(before).map((s) => s.path) : []
  const pictures = shown.length ? shown : picturesOf(turn).filter((s) => !seen.includes(s.path))

  const copy = async () => {
    await navigator.clipboard.writeText(withoutCitations(answer))
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1500)
  }

  return (
    <article className="turn">
      <p className="asked">{turn.question}</p>
      {answer && (
        <p className="answer">{withCitations(answer, sources.length, (i) => onOpen(sources[i]))}</p>
      )}
      {!answer && WAITING[phase] && <p className="waiting">{WAITING[phase]}</p>}
      {!answer && phase === "done" && <p className="small">Stopped before an answer</p>}
      {phase === "error" && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {phase !== "writing" && answer && pictures.length > 0 && (
        <Pictures hits={pictures} named={shown.length > 0} open={open} onOpen={onOpen} onGrow={onGrow} />
      )}
      {phase !== "writing" && answer && !missed && !shown.length && (
        <div className="under">
          {cited.map((i, place) => (
            <button
              key={sources[i].chunkId}
              className={open === sources[i] ? "source open" : "source"}
              onClick={() => onOpen(sources[i])}
              title={api.isChat(sources[i].path) ? sources[i].name : sources[i].path}
            >
              {named.length > 0 && <span className="number">{place + 1}</span>}
              <span className="ellipsis">{sources[i].name}</span>
              {sources[i].label && <span className="small ellipsis">{sources[i].label}</span>}
            </button>
          ))}
          <button className="quiet" onClick={copy}>
            {copied ? "Copied" : "Copy"}
          </button>
        </div>
      )}
    </article>
  )
}
