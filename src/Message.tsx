import { useState } from "react"
import type { Hit, Turn } from "./api"
import { citedSources, withCitations, withoutCitations, withoutMadeUp } from "./text"

export type Phase = "searching" | "loading" | "reading" | "writing" | "done" | "error"

const WAITING: Partial<Record<Phase, string>> = {
  searching: "Looking through your files",
  loading: "Waking up the AI",
  reading: "Reading",
}

type Props = { turn: Turn; phase: Phase; error?: string; open: Hit | null; onOpen: (hit: Hit) => void }

export default function Message({ turn, phase, error, open, onOpen }: Props) {
  const [copied, setCopied] = useState(false)
  const { sources } = turn
  const answer = withoutMadeUp(turn.answer)
  const cited = citedSources(answer, sources.length)
  const missed = phase === "done" && !cited.length && /couldn't find that/i.test(answer)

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
      {phase !== "writing" && answer && !missed && (
        <div className="under">
          {cited.map((i, place) => (
            <button
              key={sources[i].chunkId}
              className={open === sources[i] ? "source open" : "source"}
              onClick={() => onOpen(sources[i])}
              title={sources[i].path.startsWith("beeper:") ? sources[i].name : sources[i].path}
            >
              <span className="number">{place + 1}</span>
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
