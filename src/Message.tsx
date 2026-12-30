import { useState } from "react"
import * as api from "./api"
import type { Hit, Turn } from "./api"
import Cards, { asText } from "./Cards"
import Logo from "./Logo"
import Pictures from "./Pictures"
import WakingBar, { type Waking } from "./Waking"
import { citedSources, plain, withCitations, withoutCitations, withoutMadeUp } from "./text"

export type Phase = "searching" | "web" | "loading" | "reading" | "writing" | "done" | "error"

const WAITING: Partial<Record<Phase, string>> = {
  searching: "Looking through your files",
  web: "Searching the web",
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
  /** What it does on a website right now */
  doing?: string
  error?: string
  waking?: Waking | null
  open: Hit | null
  onOpen: (hit: Hit) => void
  onGrow: () => void
  /** Asks the same again on the web, if there is a browser for it */
  onWeb?: () => void
}

export default function Message({ turn, before, phase, doing, error, waking, open, onOpen, onGrow, onWeb }: Props) {
  const [copied, setCopied] = useState(false)
  const { sources, shown: chats } = turn
  const answer = withoutMadeUp(turn.writer ? plain(turn.answer) : turn.answer)
  const named = citedSources(answer, sources.length)
  // Drafts carry no numbers, but what they say can still be checked
  const used = named.length ? named : sources.flatMap((s, i) => (s.used ? [i] : []))
  // A chat that is shown needs no button to show it
  const hasChats = chats !== undefined && chats.cards.length > 0
  const isShown = (source: Hit) => hasChats && source.path.startsWith("chat:")
  const cited = used.filter((i) => !isShown(sources[i]))
  const missed = phase === "done" && !used.length && /couldn't find that/i.test(answer)

  // The web can be searched meanwhile, so that is what it says then
  const isWaking = waking && (phase !== "web" || doing?.startsWith("Waking"))

  const shown = sources.filter((s) => s.shown)
  const seen = before ? picturesOf(before).map((s) => s.path) : []
  const pictures = shown.length ? shown : picturesOf(turn).filter((s) => !seen.includes(s.path))

  const copy = async () => {
    const text = withoutCitations(answer)
    await navigator.clipboard.writeText(chats?.view === "news" ? `${text}\n\n${asText(chats)}`.trim() : text)
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1500)
  }

  return (
    <article className="turn">
      <p className="asked">{turn.question}</p>
      {answer && (
        <p className="answer">{withCitations(answer, sources.length, (i) => onOpen(sources[i]))}</p>
      )}
      {hasChats && <Cards {...chats} />}
      {!answer && !hasChats && WAITING[phase] && (
        <div className="waiting">
          <Logo size={22} motion="think" />
          {isWaking ? <WakingBar waking={waking} /> : phase === "web" && doing ? doing : WAITING[phase]}
        </div>
      )}
      {!answer && !hasChats && phase === "done" && <p className="small">Stopped before an answer</p>}
      {phase === "error" && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {phase !== "writing" && answer && pictures.length > 0 && (
        <Pictures hits={pictures} named={shown.length > 0} open={open} onOpen={onOpen} onGrow={onGrow} />
      )}
      {missed && onWeb && !sources.some((s) => api.isWeb(s.path)) && (
        <div className="under">
          <button onClick={onWeb}>Look on the web</button>
        </div>
      )}
      {phase !== "writing" && (answer || hasChats) && !missed && !shown.length && (
        <div className="under">
          {cited.map((i) => (
            <button
              key={sources[i].chunkId}
              className={open === sources[i] ? "source open" : "source"}
              onClick={() => onOpen(sources[i])}
              title={api.isChat(sources[i].path) || api.isOnline(sources[i].path) ? sources[i].name : sources[i].path}
            >
              {named.length > 0 && <span className="number">{used.indexOf(i) + 1}</span>}
              <span className="ellipsis">{sources[i].name}</span>
              {sources[i].label && <span className="small ellipsis">{sources[i].label}</span>}
            </button>
          ))}
          <button className="quiet" onClick={copy}>
            {copied ? "Copied" : "Copy"}
          </button>
          <button className="quiet" onClick={() => api.openPage("report")} title="Opens a page in your browser. The answer itself is not sent">
            Report
          </button>
        </div>
      )}
    </article>
  )
}
