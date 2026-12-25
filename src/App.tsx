import { useCallback, useEffect, useRef, useState } from "react"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"
import type { Chat, Hit, Status, Turn } from "./api"
import Connect from "./Connect"
import Magic from "./Magic"
import Memory from "./Memory"
import Message, { type Phase } from "./Message"
import Preview from "./Preview"
import Setup from "./Setup"
import Sidebar, { type View } from "./Sidebar"
import Speed from "./Speed"
import Waiting from "./Waiting"

const mac = navigator.userAgent.includes("Mac")
const OPEN_KEY = mac ? "⌘ ⇧ Space" : "Ctrl Shift Space"
const REPLY_KEY = mac ? "⌘ ⌥ R" : "Ctrl Alt R"
const STARTERS = ["What's in my folders?", "What do you know about me?"]
const CHAT_STARTER = "What are my latest messages about?"
const NOT_FOUND = /couldn't find/

function greeting() {
  const hour = new Date().getHours()
  return hour < 5 ? "Hello" : hour < 12 ? "Good morning" : hour < 17 ? "Good afternoon" : "Good evening"
}

const some = (count: number, thing: string) => `${count.toLocaleString()} ${thing}${count === 1 ? "" : "s"}`

/** What is still missing, if anything. */
function unread({ progress, counts }: Status) {
  if (progress.reading) return `It has read ${progress.done} of ${some(progress.total, "file")} so far, the rest will follow.`
  if (counts.chunks > counts.embedded) return "It is still learning what your files mean, so ask again in a bit."
  return ""
}

/** Never claims more than what was really read. */
function known(status: Status) {
  const { counts, folders, beeper } = status
  if (folders.length === 0 && !beeper.chats) return "Add a folder on the left and it can answer from your files."
  const missing = unread(status)
  if (missing) return missing
  const read = [counts.files && some(counts.files, "file"), beeper.chats && some(beeper.chats, "chat")].filter(Boolean)
  return read.length ? `It has read ${read.join(" and ")}. All of it stays on this computer.` : "There was nothing to read in your folders yet."
}

export default function App() {
  const [status, setStatus] = useState<Status | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const [chats, setChats] = useState<Chat[]>([])
  const [chat, setChat] = useState<number | null>(null)
  const [turns, setTurns] = useState<Turn[]>([])
  /** How far the newest message is. Older ones are always done. */
  const [phase, setPhase] = useState<Phase>("done")
  const [error, setError] = useState<string>()
  const [text, setText] = useState("")
  const [open, setOpen] = useState<Hit | null>(null)
  const [view, setView] = useState<View>("chat")
  const [skipped, setSkipped] = useState(false)
  const input = useRef<HTMLTextAreaElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const atEnd = useRef(true)
  const setUp = useRef(false)
  /** Goes up with every message and every change of chat, so late words cannot land in the wrong place. */
  const current = useRef(0)

  const report = useCallback((problem: unknown) => setFailure(String(problem)), [])
  const refresh = useCallback(() => api.status().then(setStatus, report), [report])
  const refreshChats = useCallback(() => api.chats().then(setChats, report), [report])

  // Indexing reports often, so refresh at most twice a second
  useEffect(() => {
    let timer: number | undefined
    refresh()
    refreshChats()
    const slow = window.setInterval(refresh, 3000)
    const changed = listen("changed", () => {
      timer ??= window.setTimeout(() => {
        timer = undefined
        refresh()
      }, 500)
    })
    const focus = listen("focus-search", () => input.current?.focus())
    return () => {
      window.clearInterval(slow)
      window.clearTimeout(timer)
      changed.then((off) => off())
      focus.then((off) => off())
    }
  }, [refresh, refreshChats])

  const send = (message: string, into: number | null, before: Turn[]) => {
    const question = message.trim()
    if (!question) return
    const id = ++current.current
    const live = (change: () => void) => current.current === id && change()
    const update = (change: (turn: Turn) => Turn) =>
      setTurns((all) => all.map((turn, i) => (i === all.length - 1 ? change(turn) : turn)))
    const fail = (problem: string) => {
      setPhase("error")
      setError(problem)
    }
    setView("chat")
    setOpen(null)
    setText("")
    setFailure(null)
    setChat(into)
    setTurns([...before, { question, answer: "", sources: [] }])
    setPhase("searching")
    api
      .ask(into, question, (event) => {
        // A new chat belongs in the list even if the user already moved on
        if (event.type === "started") refreshChats()
        live(() => {
          if (event.type === "started") setChat(event.chat)
          if (event.type === "sources") {
            update((turn) => ({ ...turn, sources: event.sources }))
            // A draft names its sources once it is written
            setPhase((now) => (now === "writing" ? now : "reading"))
          }
          if (event.type === "loading") setPhase("loading")
          if (event.type === "text") {
            update((turn) => ({ ...turn, answer: turn.answer + event.text }))
            setPhase("writing")
          }
          if (event.type === "done") setPhase("done")
          if (event.type === "error") fail(event.message)
        })
      })
      .catch((problem) => live(() => fail(String(problem))))
  }

  const busy = !["done", "error"].includes(phase)

  const stop = () => {
    if (!busy) return
    current.current++
    setPhase("done")
    api.stopAnswer().catch(report)
  }

  const show = (next: number | null) => {
    stop()
    const id = ++current.current
    setView("chat")
    setOpen(null)
    setPhase("done")
    setChat(next)
    setTurns([])
    if (next === null) window.setTimeout(() => input.current?.focus())
    else api.turns(next).then((all) => current.current === id && setTurns(all), report)
  }

  const remove = async (gone: number) => {
    if (gone === chat) show(null)
    await api.deleteChat(gone).catch(report)
    refreshChats()
  }

  // The shortcut for replying to copied text, always in a chat of its own
  const reply = useRef(send)
  useEffect(() => {
    reply.current = send
  })
  useEffect(() => {
    const copied = listen<string>("reply-to", (event) =>
      reply.current(`Reply to: ${event.payload}`, null, []),
    )
    return () => {
      copied.then((off) => off())
    }
  }, [])

  // Follow the answer while it is written, unless the user scrolled up to read
  const last: Turn | undefined = turns[turns.length - 1]
  const follow = () => {
    const box = scroller.current
    if (box && atEnd.current) box.scrollTop = box.scrollHeight
  }
  useEffect(follow, [last?.answer, phase])
  useEffect(() => {
    atEnd.current = true
    follow()
  }, [chat, turns.length])

  const needsSetup =
    status !== null &&
    (!status.modelsReady || (status.folders.length === 0 && !status.beeper.connected && !skipped))
  const hasMagic = status?.magic === true
  useEffect(() => {
    if (needsSetup) setUp.current = true
    else if (setUp.current) {
      // Right after the setup is the best moment to try it once
      setUp.current = false
      if (hasMagic && !skipped) setView("magic")
    }
  }, [needsSetup, hasMagic, skipped])

  if (!status) return <main className="setup">{failure && <p className="error">{failure}</p>}</main>
  if (needsSetup) {
    const skip = () => {
      setSkipped(true)
      setView("connect")
    }
    return <Setup status={status} onChange={refresh} onSkip={skip} />
  }

  const onKey = (event: React.KeyboardEvent) => {
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return
    event.preventDefault()
    if (!busy) send(text, chat, turns)
  }

  const starting = turns.length === 0 && chat === null
  const composer = (
    <form
      className="composer"
      onSubmit={(event) => {
        event.preventDefault()
        send(text, chat, turns)
      }}
    >
      <textarea
        ref={input}
        autoFocus
        rows={1}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={onKey}
        placeholder="Ask about your files, or say what to write"
        aria-label="Message"
      />
      {busy ? (
        <button type="button" onClick={stop}>
          Stop
        </button>
      ) : (
        <button type="submit" className="primary" disabled={!text.trim()}>
          Send
        </button>
      )}
    </form>
  )

  return (
    <div
      className={open ? "app with-preview" : "app"}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return
        if (busy) stop()
        else setOpen(null)
      }}
    >
      <Sidebar
        status={status}
        chats={chats}
        chat={view === "chat" ? chat : null}
        view={view}
        onChat={show}
        onDelete={remove}
        onView={(next) => {
          setOpen(null)
          setView(next)
        }}
        onChange={refresh}
        onError={report}
      />

      <main className="main">
        {failure && <p className="error failure">{failure}</p>}
        <p className="unseen" role="status">
          {busy ? "Working on it" : last && phase === "done" ? last.answer : ""}
        </p>

        {view === "memory" && <Memory status={status} onChange={refresh} onError={report} />}
        {view === "magic" && <Magic status={status} onChange={refresh} onError={report} />}
        {view === "connect" && <Connect beeper={status.beeper} onChange={refresh} onError={report} />}
        {view === "speed" && <Speed status={status} onChange={refresh} />}
        {view === "chat" && (
          <>
            <div
              className="chat"
              ref={scroller}
              onScroll={({ currentTarget: box }) => {
                atEnd.current = box.scrollHeight - box.scrollTop - box.clientHeight < 160
              }}
            >
              {turns.map((turn, i) => {
                const newest = i === turns.length - 1
                return (
                  <Message
                    key={i}
                    turn={turn}
                    before={turns[i - 1]}
                    phase={newest ? phase : "done"}
                    error={newest ? error : undefined}
                    open={open}
                    onOpen={setOpen}
                    onGrow={follow}
                  />
                )
              })}
              {error === undefined && last && phase === "done" && NOT_FOUND.test(last.answer) && unread(status) && (
                <p className="small">{unread(status)}</p>
              )}
              {starting && (
                <section className="start">
                  <h1>{status.name ? `${greeting()}, ${status.name}` : greeting()}</h1>
                  <p className="soft">
                    {known(status)}
                    {!status.name && (
                      <button className="quiet" onClick={() => setView("memory")}>
                        Tell it your name
                      </button>
                    )}
                  </p>
                  {composer}
                  <div className="starters">
                    {(status.beeper.chats ? [CHAT_STARTER, ...STARTERS] : STARTERS).map((starter) => (
                      <button key={starter} onClick={() => send(starter, null, [])}>
                        {starter}
                      </button>
                    ))}
                  </div>
                  <Waiting beeper={status.beeper} onDraft={(message) => send(message, null, [])} />
                  {status.magic ? (
                    <div className="magic-tip">
                      <div>
                        <h2>Magic Reply</h2>
                        <p>
                          Click into the reply box in any app and tap the right <kbd>Ctrl</kbd> twice. The reply gets
                          written right there.
                        </p>
                      </div>
                      <button onClick={() => setView("magic")}>Try it</button>
                    </div>
                  ) : (
                    <p className="small">
                      Copy a message and press <kbd>{REPLY_KEY}</kbd> to get a reply drafted.
                    </p>
                  )}
                  <p className="small">
                    <kbd>{OPEN_KEY}</kbd> opens this from anywhere.
                  </p>
                </section>
              )}
            </div>

            {!starting && composer}
          </>
        )}
      </main>

      {open && <Preview hit={open} onClose={() => setOpen(null)} onError={report} />}
    </div>
  )
}
