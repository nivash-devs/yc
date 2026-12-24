import { useCallback, useEffect, useRef, useState } from "react"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"
import type { Hit, Status } from "./api"
import Preview from "./Preview"
import Setup from "./Setup"
import Sidebar from "./Sidebar"
import { firstCitation, snippet, withCitations } from "./text"

/** How many of the hits the model reads. Matches READ in search.rs. */
const READ = 5
const RECENT_KEY = "recent-questions"
const shortcut = navigator.userAgent.includes("Mac") ? "⌘ ⇧ Space" : "Ctrl Shift Space"

const WAITING = { searching: "Searching", loading: "Waking up the AI", reading: "Reading the best matches" }

type Phase = "searching" | "loading" | "reading" | "writing" | "done" | "error"
type Result = { question: string; hits: Hit[]; answer: string; phase: Phase; error?: string }

function readRecent(): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]")
    return Array.isArray(saved) ? saved.filter((q) => typeof q === "string") : []
  } catch {
    return []
  }
}

export default function App() {
  const [status, setStatus] = useState<Status | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const [question, setQuestion] = useState("")
  const [result, setResult] = useState<Result | null>(null)
  const [selected, setSelected] = useState(0)
  const [recent, setRecent] = useState(readRecent)
  const input = useRef<HTMLInputElement>(null)
  const asked = useRef(0)
  /** Set once the user picks a source, so the answer does not move the preview away from it. */
  const picked = useRef(false)

  const report = useCallback((error: unknown) => setFailure(String(error)), [])

  // Indexing reports often, so refresh at most twice a second
  useEffect(() => {
    let timer: number | undefined
    let alive = true
    const refresh = () => {
      timer = undefined
      api.status().then((s) => alive && setStatus(s), report)
    }
    refresh()
    const slow = window.setInterval(refresh, 3000)
    const changed = listen("changed", () => {
      timer ??= window.setTimeout(refresh, 500)
    })
    const focus = listen("focus-search", () => {
      input.current?.focus()
      input.current?.select()
    })
    return () => {
      alive = false
      window.clearInterval(slow)
      window.clearTimeout(timer)
      changed.then((off) => off())
      focus.then((off) => off())
    }
  }, [report])

  const refresh = () => api.status().then(setStatus, report)

  const run = (text: string) => {
    const q = text.trim()
    if (!q) return
    const id = ++asked.current
    setQuestion(q)
    setSelected(0)
    picked.current = false
    setFailure(null)
    setResult({ question: q, hits: [], answer: "", phase: "searching" })
    const next = [q, ...recent.filter((r) => r !== q)].slice(0, 8)
    setRecent(next)
    localStorage.setItem(RECENT_KEY, JSON.stringify(next))

    const update = (change: (r: Result) => Result) => {
      // Late words from an older question must not land in the new answer
      if (asked.current === id) setResult((r) => r && change(r))
    }
    api
      .ask(q, (event) => {
        if (event.type === "hits") update((r) => ({ ...r, hits: event.hits, phase: "reading" }))
        if (event.type === "loading") update((r) => ({ ...r, phase: "loading" }))
        if (event.type === "text") update((r) => ({ ...r, answer: r.answer + event.text, phase: "writing" }))
        if (event.type === "done") update((r) => ({ ...r, phase: "done" }))
        if (event.type === "error") update((r) => ({ ...r, phase: "error", error: event.message }))
      })
      .catch((error) => update((r) => ({ ...r, phase: "error", error: String(error) })))
  }

  const pick = (index: number) => {
    picked.current = true
    setSelected(index)
  }

  // Show the page the answer came from as soon as the answer names it
  const cited = result ? firstCitation(result.answer, Math.min(READ, result.hits.length)) : null
  useEffect(() => {
    if (cited !== null && !picked.current) setSelected(cited)
  }, [cited])

  // Keep the chosen source in view when it is picked with the arrow keys
  useEffect(() => {
    if (picked.current) document.querySelector(".hit.selected")?.scrollIntoView({ block: "nearest" })
  }, [selected])

  const stop = () => {
    asked.current++
    api.stopAnswer().catch(report)
    // Stopped before anything was found, so there is nothing to show yet
    setResult((r) => (r?.hits.length ? { ...r, phase: "done" } : null))
  }

  const clear = () => {
    stop()
    setResult(null)
    setQuestion("")
    input.current?.focus()
  }

  const onKey = (event: React.KeyboardEvent) => {
    if (event.key === "Escape") clear()
    if (!result?.hits.length) return
    if (event.key === "ArrowDown") {
      event.preventDefault()
      pick(Math.min(selected + 1, result.hits.length - 1))
    }
    if (event.key === "ArrowUp") {
      event.preventDefault()
      pick(Math.max(selected - 1, 0))
    }
  }

  if (!status) return <main className="setup">{failure && <p className="error">{failure}</p>}</main>
  if (!status.modelsReady || status.folders.length === 0) return <Setup status={status} onChange={refresh} />

  const hit = result?.hits[selected]
  const busy = result && !["done", "error"].includes(result.phase)
  const waiting = status.counts.chunks - status.counts.embedded

  return (
    <div className={hit ? "app with-preview" : "app"}>
      <Sidebar status={status} onChange={refresh} onError={report} />

      <main className="main" onKeyDown={onKey}>
        <form
          className="search"
          onSubmit={(event) => {
            event.preventDefault()
            run(question)
          }}
        >
          <input
            ref={input}
            autoFocus
            value={question}
            onChange={(event) => setQuestion(event.target.value)}
            placeholder="Ask anything about your files"
            aria-label="Question"
            spellCheck={false}
          />
          {busy ? (
            <button type="button" onClick={stop}>
              Stop
            </button>
          ) : (
            <button type="submit" className="primary" disabled={!question.trim()}>
              Ask
            </button>
          )}
        </form>

        {failure && <p className="error">{failure}</p>}
        <p className="unseen" role="status">
          {result && { ...WAITING, writing: "Answering", done: `Done. ${result.answer}`, error: "" }[result.phase]}
        </p>

        {!result && (
          <section className="start">
            {recent.length > 0 ? (
              <>
                <h2>Recent questions</h2>
                <ul className="recent">
                  {recent.map((q) => (
                    <li key={q}>
                      <button onClick={() => run(q)}>{q}</button>
                    </li>
                  ))}
                </ul>
              </>
            ) : (
              <>
                <h2>Ask it like you would ask a person</h2>
                <p>
                  Try something like “when does the rent agreement end” or “how much did we bill in March”. You get the
                  answer and the exact page it came from.
                </p>
              </>
            )}
            <p className="hint">
              <kbd>{shortcut}</kbd> brings this window up from anywhere
            </p>
          </section>
        )}

        {result && (
          <div className="results">
            <Written result={result} onOpen={pick} />

            {result.hits.length > 0 && (
              <section>
                <h2>Where it came from</h2>
                <ol className="hits">
                  {result.hits.map((h, i) => (
                    <li key={h.chunkId}>
                      <button
                        className={i === selected ? "hit selected" : "hit"}
                        aria-current={i === selected || undefined}
                        onClick={() => pick(i)}
                      >
                        <span className="hit-title">
                          {i < READ && <span className="number">{i + 1}</span>}
                          <span className="hit-name">{h.name}</span>
                          <span className="hit-place">{h.label}</span>
                        </span>
                        <span className="hit-text">{snippet(h.text, result.question)}</span>
                      </button>
                    </li>
                  ))}
                </ol>
              </section>
            )}

            {result.phase === "done" && result.hits.length === 0 && (
              <p className="answer">
                {status.counts.files === 0
                  ? "Your files have not been read yet. Try again in a moment."
                  : "Nothing in your files matches that."}
              </p>
            )}
            {waiting > 0 && result.phase !== "searching" && (
              <p className="hint">Still learning your files, so some matches may be missing for now.</p>
            )}
          </div>
        )}
      </main>

      {hit && <Preview hit={hit} onError={report} />}
    </div>
  )
}

function Written({ result, onOpen }: { result: Result; onOpen: (index: number) => void }) {
  if (result.phase === "error") {
    return (
      <p className="error" role="alert">
        {result.error}
      </p>
    )
  }
  if (result.answer) {
    return (
      <p className="answer">
        {withCitations(result.answer, Math.min(READ, result.hits.length), onOpen)}
      </p>
    )
  }
  const label = WAITING[result.phase as keyof typeof WAITING]
  return label ? <p className="waiting">{label}</p> : null
}
