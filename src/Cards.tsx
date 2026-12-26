import { useEffect, useRef, useState } from "react"
import * as api from "./api"
import type { Card, Line, Shown } from "./api"

/** More at once would bury the ones that matter, the rest is one click away. */
const FIRST = 5
/** A longer message is cut until the user wants all of it. */
const LONGEST = 280

/** Kept for a while, so going back to the list does not load them again. */
const loaded = new Map<string, Promise<string>>()

function load(place: string, large: boolean) {
  const key = `${place} ${large}`
  let url = loaded.get(key)
  if (!url) {
    url = api.chatPicture(place, large)
    loaded.set(key, url)
  }
  return url
}

export function forgetPictures() {
  for (const url of loaded.values()) url.then(URL.revokeObjectURL, () => {})
  loaded.clear()
}

/** Chats and mails with an answer, as a list by app or as the messages themselves. */
export default function Cards({ view, cards }: Shown) {
  const [open, setOpen] = useState<string | null>(null)
  const opened = cards.find((card) => card.id && card.id === open)
  if (opened) return <Chat card={opened} onBack={() => setOpen(null)} />
  if (view === "messages") {
    return (
      <div className="talks">
        {cards.map((card) => (
          <section key={card.id}>
            {(cards.length > 1 || !card.direct) && (
              <h2>
                {card.title}, {card.network}
              </h2>
            )}
            <Lines card={card} lines={card.lines} />
          </section>
        ))}
      </div>
    )
  }
  const apps = [...new Set(cards.map((card) => card.network))]
  return (
    <div className="talks">
      {apps.map((app) => (
        <AppNews key={app} app={app} cards={cards.filter((card) => card.network === app)} onOpen={setOpen} />
      ))}
    </div>
  )
}

type NewsProps = { app: string; cards: Card[]; onOpen: (id: string) => void }

/** One line for each chat of an app. Mails have no app over them. */
function AppNews({ app, cards, onOpen }: NewsProps) {
  const [all, setAll] = useState(false)
  const shown = all ? cards : cards.slice(0, FIRST)
  return (
    <section>
      {app && <h2>{app}</h2>}
      <ul className="cards">
        {shown.map((card, i) => (
          <li key={card.id || i}>
            {card.lines.length > 0 ? (
              <button className="card" onClick={() => onOpen(card.id)}>
                <Summary card={card} />
              </button>
            ) : (
              <div className="card">
                <Summary card={card} />
              </div>
            )}
          </li>
        ))}
      </ul>
      {shown.length < cards.length && (
        <button className="more" onClick={() => setAll(true)}>
          {cards.length - shown.length} more
        </button>
      )}
    </section>
  )
}

function Summary({ card }: { card: Card }) {
  const pictures = card.lines.flatMap((line) => line.pictures)
  const picture = pictures[pictures.length - 1] as string | undefined
  return (
    <>
      <Face name={card.title} place={card.face} />
      <span className="card-words">
        <span className="card-top">
          <span className="card-name">{card.title}</span>
          {card.time > 0 && <span className="card-where">{when(card.time)}</span>}
        </span>
        <span className="card-text">{card.text}</span>
        {card.waiting && <span className="card-waiting">Waiting for your answer</span>}
      </span>
      {picture !== undefined && <Picture place={picture} />}
    </>
  )
}

/** The last messages of one chat, with their pictures where they belong. */
function Chat({ card, onBack }: { card: Card; onBack: () => void }) {
  const list = useRef<HTMLDivElement>(null)

  // The newest message is at the end, also after a picture above it has loaded
  useEffect(() => {
    const box = list.current
    if (!box) return
    const toEnd = () => box.scrollTo(0, box.scrollHeight)
    toEnd()
    box.addEventListener("load", toEnd, { capture: true })
    const stop = () => box.removeEventListener("load", toEnd, { capture: true })
    box.addEventListener("wheel", stop, { once: true })
    box.addEventListener("pointerdown", stop, { once: true })
    return stop
  }, [])

  return (
    <div className="chat-open">
      <div className="chat-open-head">
        <button onClick={onBack}>Back</button>
        <span className="card-name">{card.title}</span>
        <button onClick={() => api.openApp(card.network)}>Open {card.network}</button>
      </div>
      <div className="chat-open-lines" ref={list}>
        <Lines card={card} lines={card.lines} />
      </div>
    </div>
  )
}

/** Every message on its own, with who wrote it and when. */
function Lines({ card, lines }: { card: Card; lines: Line[] }) {
  return (
    <ol className="chat-lines">
      {lines.map((line, i) => (
        <Message key={i} line={line} face={card.direct && line.who !== "You" ? card.face : null} />
      ))}
    </ol>
  )
}

function Message({ line, face }: { line: Line; face: string | null }) {
  const [isWhole, setIsWhole] = useState(false)
  const text = line.pictures.length ? line.text.replace(/\s*\((photo|video)\)/g, "").trim() : line.text
  const isLong = text.length > LONGEST
  const shown = isLong && !isWhole ? `${text.slice(0, LONGEST).replace(/\s+\S*$/, "")}…` : text
  return (
    <li>
      <Face name={line.who} place={face} />
      <div className="card-words">
        <span className="card-top">
          <span className="card-name">{line.who}</span>
          <span className="card-where">{when(line.time)}</span>
        </span>
        {line.reply && <span className="chat-reply">↳ replying to {line.reply}</span>}
        {line.pictures.map((place) => (
          <Picture key={place} place={place} large />
        ))}
        {shown && <span className="chat-text">{shown}</span>}
        {isLong && (
          <button className="quiet" onClick={() => setIsWhole(!isWhole)}>
            {isWhole ? "Show less" : "Show more"}
          </button>
        )}
      </div>
    </li>
  )
}

/** The picture of a person or group, or their first letters. */
function Face({ name, place }: { name: string; place: string | null }) {
  const url = useChatPicture(place, false)
  if (url) return <img className="face" src={url} alt="" />
  const letters = name.split(/\s+/).map((word) => [...word.replace(/[^\p{L}\p{N}]/gu, "")][0] ?? "")
  const first = letters.filter(Boolean)
  const shown = first.length > 1 ? first[0] + first[first.length - 1] : (first[0] ?? "")
  // The same person always gets the same colour
  const hue = [...name].reduce((sum, letter) => (sum * 31 + letter.codePointAt(0)!) % 360, 7)
  return (
    <span className="face" style={{ background: `oklch(0.44 0.07 ${hue})` }} aria-hidden="true">
      {shown.toUpperCase()}
    </span>
  )
}

/** The address of a stored picture. Null until it is there, undefined if it is gone. */
function useChatPicture(place: string | null, large: boolean) {
  const [made, setMade] = useState<{ place: string; url?: string } | null>(null)
  useEffect(() => {
    if (!place) return
    let alive = true
    load(place, large).then(
      (url) => alive && setMade({ place, url }),
      () => alive && setMade({ place }),
    )
    return () => {
      alive = false
    }
  }, [place, large])
  return made && made.place === place ? made.url : null
}

function Picture({ place, large = false }: { place: string; large?: boolean }) {
  const [isWhole, setIsWhole] = useState(false)
  const url = useChatPicture(place, large)
  if (url === undefined) return large ? <span className="chat-text soft">This picture isn't on this computer</span> : null
  if (!url) return <span className="card-picture wait" />
  if (!large) return <img className="card-picture" src={url} alt="" />
  return (
    <button
      className={isWhole ? "chat-picture whole" : "chat-picture"}
      onClick={() => setIsWhole(!isWhole)}
      aria-label={isWhole ? "Make it smaller" : "Make it bigger"}
    >
      <img src={url} alt="" />
    </button>
  )
}

/** "14:05", "yesterday 21:10" or "Friday 09:00". */
export function when(time: number) {
  const then = new Date(time)
  const clock = then.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(time).setHours(0, 0, 0, 0)) / 86400000)
  if (days <= 0) return clock
  if (days === 1) return `yesterday ${clock}`
  const day = days < 7 ? { weekday: "long" as const } : { day: "numeric" as const, month: "long" as const }
  return `${then.toLocaleDateString("en-GB", day)} ${clock}`
}

/** For the Copy button. */
export function asText({ view, cards }: Shown) {
  const lines = (card: Card) => card.lines.map((line) => `${when(line.time)} ${line.who}: ${line.text}`).join("\n")
  return cards
    .map((card) => (view === "messages" ? `${card.title}, ${card.network}\n${lines(card)}` : `${card.title}: ${card.text}`))
    .join(view === "messages" ? "\n\n" : "\n")
}
