import { useEffect, useRef, useState } from "react"
import type { MouseEvent } from "react"
import { invoke } from "@tauri-apps/api/core"

export type Line = { who: string; text: string; time: number; pictures: number[] }
export type Card = {
  title: string
  network: string
  time: number
  waiting: boolean
  text: string
  is_written: boolean
  lines: Line[]
  face: number | null
}

/** Kept while the drawer is open, so going back to the list does not load them again. */
const loaded = new Map<string, Promise<string>>()

function load(id: number, large: boolean) {
  const key = `${id} ${large}`
  let url = loaded.get(key)
  if (!url) {
    url = invoke<ArrayBuffer>("magic_picture", { id, large }).then((bytes) =>
      URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" })),
    )
    loaded.set(key, url)
  }
  return url
}

export function forgetPictures() {
  for (const url of loaded.values()) url.then(URL.revokeObjectURL, () => {})
  loaded.clear()
}

export default function Cards({ cards }: { cards: Card[] }) {
  const [open, setOpen] = useState<number | null>(null)
  if (open !== null && cards[open]) return <Chat card={cards[open]} onBack={() => setOpen(null)} />
  return (
    <ul className="cards">
      {cards.map((card, i) => (
        <li key={i}>
          {card.lines.length > 0 ? (
            <button className="card" onClick={() => setOpen(i)}>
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
  )
}

function Summary({ card }: { card: Card }) {
  // The newest picture says the most
  const pictures = card.lines.flatMap((line) => line.pictures).reverse()
  const [first] = pictures
  return (
    <>
      <span className="card-words">
        <span className="card-top">
          <span className="card-name">{card.title}</span>
          <span className="card-where">{[card.network, card.time ? when(card.time) : ""].filter(Boolean).join(", ")}</span>
        </span>
        <span className={card.is_written ? "card-text" : "card-text raw"}>{card.text}</span>
        {card.waiting && <span className="card-waiting">Waiting for your answer</span>}
      </span>
      {first !== undefined ? (
        <span className="card-side">
          <Picture id={first} />
          {pictures.length > 1 && <span className="card-more">{pictures.length} pictures</span>}
        </span>
      ) : (
        card.face !== null && <Picture id={card.face} className="face" />
      )}
    </>
  )
}

/** The last messages, with their pictures where they belong. */
function Chat({ card, onBack }: { card: Card; onBack: () => void }) {
  const list = useRef<HTMLOListElement>(null)

  // The newest message is at the end, also after a picture above it has loaded
  useEffect(() => {
    const lines = list.current
    if (!lines) return
    const toEnd = () => lines.scrollTo(0, lines.scrollHeight)
    toEnd()
    lines.addEventListener("load", toEnd, { capture: true })
    const stop = () => lines.removeEventListener("load", toEnd, { capture: true })
    lines.addEventListener("wheel", stop, { once: true })
    lines.addEventListener("pointerdown", stop, { once: true })
    return stop
  }, [])

  return (
    <div className="chat-open">
      <div className="chat-open-head">
        <button onClick={onBack}>Back</button>
        <span className="card-name">{card.title}</span>
        <button onClick={() => invoke("magic_open", { name: card.network })}>Open {card.network}</button>
      </div>
      <ol className="chat-lines" ref={list}>
        {card.lines.map((line, i) => {
          const before = card.lines[i - 1]
          const text = line.pictures.length ? line.text.replace(/\s*\((photo|video)\)/g, "").trim() : line.text
          return (
            <li key={i} className={line.who === "You" ? "mine" : ""}>
              {before?.who !== line.who && (
                <span className="card-where">
                  {line.who}, {when(line.time)}
                </span>
              )}
              {line.pictures.map((id) => (
                <Picture key={id} id={id} large />
              ))}
              {text && <span className="chat-text">{text}</span>}
            </li>
          )
        })}
      </ol>
    </div>
  )
}

type PictureProps = { id: number; className?: string; large?: boolean }

function Picture({ id, className = "", large = false }: PictureProps) {
  const [url, setUrl] = useState<string | null>(null)
  const [isGone, setIsGone] = useState(false)
  const [isWhole, setIsWhole] = useState(false)

  useEffect(() => {
    let alive = true
    load(id, large).then(
      (made) => alive && setUrl(made),
      () => alive && setIsGone(true),
    )
    return () => {
      alive = false
    }
  }, [id, large])

  if (isGone) return large ? <span className="chat-text raw">This picture isn't on this computer</span> : null
  if (!url) return <span className={`card-picture wait ${className}`} />
  if (!large) return <img className={`card-picture ${className}`} src={url} alt="" />
  const toggle = (event: MouseEvent) => {
    event.stopPropagation()
    setIsWhole(!isWhole)
  }
  return (
    <button className={isWhole ? "chat-picture whole" : "chat-picture"} onClick={toggle} aria-label="Make it bigger or smaller">
      <img src={url} alt="" />
    </button>
  )
}

function when(time: number) {
  const then = new Date(time)
  const days = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(time).setHours(0, 0, 0, 0)) / 86400000)
  if (days === 0) return then.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" })
  return days === 1 ? "yesterday" : then.toLocaleDateString("en-GB", { weekday: "long" })
}
