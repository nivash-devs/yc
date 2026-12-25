import { useEffect, useLayoutEffect, useRef, useState } from "react"
import type { KeyboardEvent } from "react"
import { invoke } from "@tauri-apps/api/core"
import { listen } from "@tauri-apps/api/event"

type Note = {
  state: "menu" | "reading" | "waking" | "writing" | "done" | "problem" | "result" | "closed"
  title: string
  text: string
  sources: string[]
}

const TASKS = [
  { id: "reply", name: "Reply", about: "Answers the message on your screen" },
  { id: "summary", name: "Summarize", about: "Says what this page is about" },
  { id: "correct", name: "Fix my text", about: "Corrects what you wrote in the box" },
]

const close = () => invoke("magic_close")

/** Comes in from the left edge of the screen when the right Ctrl key is tapped. */
export default function Drawer() {
  const [note, setNote] = useState<Note>({ state: "menu", title: "", text: "", sources: [] })
  // Keeps its content while it slides out
  const [isOut, setIsOut] = useState(true)
  const [opened, setOpened] = useState(0)
  const card = useRef<HTMLDivElement>(null)

  useEffect(() => {
    document.title = "Magic Reply"
    document.documentElement.classList.add("see-through")
    const heard = listen<Note>("note", ({ payload }) => {
      setIsOut(payload.state === "closed")
      if (payload.state === "closed") return
      setNote(payload)
      if (payload.state === "menu") setOpened((n) => n + 1)
    })
    const onKey = (event: globalThis.KeyboardEvent) => event.key === "Escape" && close()
    window.addEventListener("keydown", onKey)
    return () => {
      heard.then((off) => off())
      window.removeEventListener("keydown", onKey)
    }
  }, [])

  // The window is only as high as the card
  useLayoutEffect(() => {
    if (!card.current) return
    const watcher = new ResizeObserver(([entry]) => {
      invoke("magic_height", { height: Math.ceil(entry.borderBoxSize[0].blockSize) })
    })
    watcher.observe(card.current)
    return () => watcher.disconnect()
  }, [])

  return (
    <div className={isOut ? "drawer out" : "drawer"} ref={card}>
      {note.state === "menu" ? (
        <Menu key={opened} />
      ) : note.state === "result" ? (
        <Result note={note} />
      ) : (
        <div className={`drawer-note ${note.state}`} role="status">
          <span className="drawer-mark" />
          <div>
            <p>{note.text}</p>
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
        placeholder="Tell me what to write"
        aria-label="Tell me what to write, or ask something"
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
    </div>
  )
}

function Result({ note }: { note: Note }) {
  const [copied, setCopied] = useState(false)
  return (
    <div className="drawer-result">
      <h1>{note.title}</h1>
      <p>{note.text}</p>
      <Sources names={note.sources} />
      <div>
        <button onClick={() => invoke("magic_copy", { text: note.text }).then(() => setCopied(true))}>
          {copied ? "Copied" : "Copy"}
        </button>
        <button onClick={close}>Close</button>
      </div>
    </div>
  )
}

function Sources({ names }: { names: string[] }) {
  if (names.length === 0) return null
  return <p className="drawer-sources">From {names.join(", ")}</p>
}
