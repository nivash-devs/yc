import { useEffect, useLayoutEffect, useRef, useState } from "react"
import type { KeyboardEvent } from "react"
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"
import Cards, { asText, forgetPictures } from "./Cards"
import { KEY } from "./keys"
import Logo from "./Logo"
import WakingBar, { useWaking } from "./Waking"

type Note = {
  state:
    | "menu"
    | "offer"
    | "ask"
    | "listening"
    | "reading"
    | "waking"
    | "writing"
    | "done"
    | "problem"
    | "result"
    | "morning"
    | "closed"
  title: string
  text: string
  sources: string[]
  heard: string
  cards: api.Card[]
  view: api.Shown["view"]
  /** Pages and pictures the answer came from */
  pages: Page[]
  /** Only if there is more than one thing to do */
  steps: Step[]
  /** What the steps before found */
  parts: Note[]
}
type Step = {
  text: string
  state: "waiting" | "working" | "done" | "failed"
  result: string
}
type Page = { name: string; path: string; page: number | null }

const EMPTY: Note = {
  state: "menu",
  title: "",
  text: "",
  sources: [],
  heard: "",
  cards: [],
  view: "",
  pages: [],
  steps: [],
  parts: [],
}
const BUSY: Note["state"][] = ["reading", "waking", "writing"]
const WIDTH = 368
const WIDE = 480

const TASKS = [
  { id: "reply", name: "Reply", about: "Answers the message on your screen" },
  { id: "summary", name: "Summarize", about: "Says what this page is about" },
  {
    id: "correct",
    name: "Fix my text",
    about: "Corrects what you wrote in the box",
  },
]

const close = () => invoke("magic_close")

/** Comes in from the left edge of the screen when the right Alt or Option key is tapped. */
export default function Drawer() {
  const [note, setNote] = useState<Note>(EMPTY)
  // Keeps its content while it slides out
  const [isOut, setIsOut] = useState(true)
  const [opened, setOpened] = useState(0)
  const card = useRef<HTMLDivElement>(null)
  const waking = useWaking()

  useEffect(() => {
    document.title = "Entopia"
    document.documentElement.classList.add("see-through")
    const heard = listen<Note>("note", ({ payload }) => {
      setIsOut(payload.state === "closed")
      if (payload.state === "closed") return
      setNote(payload)
      if (payload.state === "menu" || (payload.state === "reading" && payload.parts.length === 0)) forgetPictures()
      if (payload.state === "menu") setOpened((n) => n + 1)
    })
    const onKey = (event: globalThis.KeyboardEvent) => event.key === "Escape" && close()
    window.addEventListener("keydown", onKey)
    return () => {
      heard.then((off) => off())
      window.removeEventListener("keydown", onKey)
    }
  }, [])

  // The window is only as big as the card
  const hasPictures = (part: Note) => part.state === "result" && part.cards.length + part.pages.length > 0
  const width = [note, ...note.parts].some(hasPictures) ? WIDE : WIDTH
  useLayoutEffect(() => {
    if (!card.current) return
    const watcher = new ResizeObserver(([entry]) => {
      invoke("magic_size", {
        width,
        height: Math.ceil(entry.borderBoxSize[0].blockSize),
      })
    })
    watcher.observe(card.current)
    return () => watcher.disconnect()
  }, [width])

  return (
    <div className={isOut ? "drawer out" : "drawer"} style={{ width }} ref={card}>
      {note.state === "menu" ? (
        <Menu key={opened} />
      ) : note.steps.length > 0 ? (
        <Steps note={note} />
      ) : note.state === "result" ? (
        <Result note={note} />
      ) : note.state === "morning" ? (
        <Morning text={note.text} />
      ) : note.state === "offer" ? (
        <Offer />
      ) : note.state === "ask" ? (
        <Ask note={note} />
      ) : note.state === "listening" ? (
        <Listening />
      ) : (
        <div className={`drawer-note ${note.state}`} role="status">
          <Logo size={22} motion={BUSY.includes(note.state) ? "think" : "still"} />
          <div>
            <Heard text={note.heard} />
            {note.state === "waking" && waking ? <WakingBar waking={waking} /> : <p>{note.text}</p>}
            <Sources names={note.sources} />
          </div>
        </div>
      )}
    </div>
  )
}

function Menu() {
  const [text, setText] = useState("")
  const [at, setAt] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const run = (task: string) => invoke("magic_do", { task, text })

  useEffect(() => {
    const focus = () => input.current?.focus()
    focus()
    window.addEventListener("focus", focus)
    return () => window.removeEventListener("focus", focus)
  }, [])

  const onKey = (event: KeyboardEvent) => {
    if (event.key === "Enter") {
      run(text.trim() ? "say" : TASKS[at].id)
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const step = event.key === "ArrowDown" ? 1 : TASKS.length - 1
      setAt((at + step) % TASKS.length)
      setText("")
    } else {
      return
    }
    event.preventDefault()
  }

  return (
    <div className="drawer-menu">
      <input
        ref={input}
        value={text}
        placeholder="Tell me everything you want done"
        aria-label="Tell me what to open, write or find, as much as you want"
        spellCheck={false}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={onKey}
      />
      <ul>
        {TASKS.map((task, i) => (
          <li key={task.id}>
            <button
              className={!text && i === at ? "on" : ""}
              onMouseEnter={() => setAt(i)}
              onClick={() => run(task.id)}
              tabIndex={-1}
            >
              <span>{task.name}</span>
              <span>{task.about}</span>
            </button>
          </li>
        ))}
      </ul>
      <p className="drawer-tip">Or hold right {KEY} and talk</p>
    </div>
  )
}

/** The stones follow the voice, so it is clear that the microphone works. */
function Listening() {
  const [on, setOn] = useState(false)
  const stones = useRef<HTMLDivElement>(null)

  useEffect(() => {
    let shown = 0
    const heard = listen<number>("level", ({ payload }) => {
      setOn(true)
      // Falls slower than it rises, like a voice sounds
      shown = Math.max(payload, shown * 0.82)
      stones.current?.style.setProperty("--level", shown.toFixed(3))
    })
    return () => {
      heard.then((off) => off())
    }
  }, [])

  return (
    <div className="drawer-listening" role="status" ref={stones}>
      <Logo size={52} motion={on ? "listen" : "think"} />
      <div>
        <p>{on ? "Listening" : "One moment"}</p>
        <p className="drawer-hint">Let go when you're done</p>
      </div>
    </div>
  )
}

/** Once a day, when the user is back. */
function Morning({ text }: { text: string }) {
  const [hello, ...rest] = text.split("\n")
  return (
    <div className="drawer-result">
      <h1>{hello}</h1>
      <p>{rest.join("\n")}</p>
      <div className="drawer-buttons">
        <button className="main" onClick={() => invoke("show_app")}>
          Show me
        </button>
        <button onClick={close}>Later</button>
      </div>
    </div>
  )
}

function Offer() {
  return (
    <div className="drawer-result">
      <h1>Talk to Entopia</h1>
      <p>It needs a voice model for that, 416 MB, once. Your voice never leaves this computer.</p>
      <div className="drawer-buttons">
        <button className="main" onClick={() => invoke("magic_do", { task: "voice", text: "" })}>
          Download
        </button>
        <button onClick={close}>Not now</button>
      </div>
    </div>
  )
}

/** Only the user knows if it is a yes. The reply is written after the click. */
function Ask({ note }: { note: Note }) {
  const say = (text: string) => invoke("magic_do", { task: "say", text })
  return (
    <div className="drawer-result">
      <Heard text={note.heard} />
      <h1>{note.title}</h1>
      <p>{note.text}</p>
      <div className="drawer-buttons">
        <button className="main" onClick={() => say("reply yes")}>
          Yes
        </button>
        <button onClick={() => say("reply no")}>No</button>
        <button onClick={close}>Close</button>
      </div>
    </div>
  )
}

function Heard({ text }: { text: string }) {
  return text ? <p className="drawer-heard">{text}</p> : null
}

/** Everything the user asked for in one go, ticked off one by one, with what was found below. */
function Steps({ note }: { note: Note }) {
  const isDone = note.steps.every((step) => step.state === "done" || step.state === "failed")
  // The answer that is being written is not one of the parts yet
  const parts = note.state === "result" && !isDone ? [...note.parts, note] : note.parts
  // In the end those with an answer below need no line of their own
  const shown = isDone ? note.steps.filter((step) => step.result) : note.steps
  return (
    <div className="drawer-result">
      <Heard text={note.heard} />
      <div className="todo-all">
        <ol className="todo">
          {shown.map((step, i) => (
            <li key={i} className={step.state}>
              <span className="step-mark" aria-label={step.state} />
              <span>
                {step.state === "done" && step.result ? step.result : step.text}
                {step.state === "failed" && <small>{step.result}</small>}
                {step.state === "working" && note.state !== "result" && note.text && <small>{note.text}</small>}
              </span>
            </li>
          ))}
        </ol>
        {parts.map((part, i) => (
          <section className="step-part" key={i}>
            <Found note={part} />
          </section>
        ))}
      </div>
      {isDone && note.state === "result" && <Buttons text={note.parts.map(wholeText).join("\n\n") || note.text} />}
    </div>
  )
}

function Result({ note }: { note: Note }) {
  return (
    <div className="drawer-result">
      <Heard text={note.heard} />
      <Found note={note} />
      <Buttons text={wholeText(note)} />
    </div>
  )
}

/** What the Copy button takes. */
function wholeText(note: Note) {
  return note.view === "news" ? `${note.text}\n\n${asText(note)}`.trim() : note.text
}

function Found({ note }: { note: Note }) {
  // For mails the cards say it all
  const isAnswer = note.cards.length > 0 && note.view !== "" && note.text !== ""
  return (
    <>
      {note.title && <h1>{note.title}</h1>}
      {isAnswer && <p>{note.text}</p>}
      {note.cards.length > 0 ? (
        <Cards cards={note.cards} view={note.view} />
      ) : (
        <div className="answer-row">
          <p>{note.text}</p>
          {note.pages.length > 0 && (
            <ul className="answer-pages">
              {note.pages.map((page) => (
                <PagePicture key={`${page.path} ${page.page}`} page={page} />
              ))}
            </ul>
          )}
        </div>
      )}
      {note.pages.length === 0 && <Sources names={note.sources} />}
    </>
  )
}

function Buttons({ text }: { text: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <div className="drawer-buttons">
      {text && (
        <button onClick={() => invoke("magic_copy", { text }).then(() => setCopied(true))}>
          {copied ? "Copied" : "Copy"}
        </button>
      )}
      <button onClick={close}>Close</button>
    </div>
  )
}

/** The page an answer came from. A click opens the file. */
function PagePicture({ page }: { page: Page }) {
  const [url, setUrl] = useState<string | null>(null)

  useEffect(() => {
    let alive = true
    let made: string | undefined
    // Text files have no picture, their name is enough
    api.pagePicture(page.path, page.page, true).then(
      (picture) => {
        made = picture
        if (alive) setUrl(picture)
        else URL.revokeObjectURL(picture)
      },
      () => {},
    )
    return () => {
      alive = false
      if (made) URL.revokeObjectURL(made)
    }
  }, [page.path, page.page])

  return (
    <li>
      <button onClick={() => api.openFile(page.path)} title={`Open ${page.name}`}>
        {url && <img src={url} alt="" />}
        <span>
          {page.name}
          {page.page ? `, page ${page.page}` : ""}
        </span>
      </button>
    </li>
  )
}

function Sources({ names }: { names: string[] }) {
  if (names.length === 0) return null
  return <p className="drawer-sources">From {names.join(", ")}</p>
}
