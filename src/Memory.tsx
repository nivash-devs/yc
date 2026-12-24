import { useEffect, useRef, useState } from "react"
import * as api from "./api"
import type { MemoryPart, Status } from "./api"
import { Bar } from "./Sidebar"

type Props = { learning: Status["learning"]; onChange: () => void; onError: (error: unknown) => void }

export default function Memory({ learning, onChange, onError }: Props) {
  const { running, current, done, left, error } = learning
  const learn = (start: boolean) => api.learn(start).then(onChange, onError)

  return (
    <div className="memory">
      <h1>What it knows about you</h1>
      <p className="soft">
        This stays on your computer. It is used in every chat, and you can change or delete any of it.
      </p>

      <Part
        part="told"
        title="You told it"
        hint="Write anything it should always know. In a chat, “remember that my exam is on 4 March” adds a line here."
        onError={onError}
      />
      <Part
        part="style"
        title="How you write"
        hint="Paste a few messages you really sent. Drafts will sound like you."
        onError={onError}
      />
      <Part
        part="about"
        title="Learned from your files"
        hint="Empty until it has read your files."
        onError={onError}
      />

      <div className="learn">
        {running ? (
          <>
            <Bar value={done / (done + left)} />
            <p className="small ellipsis">{current ? `Getting to know ${current}` : "Writing notes"}</p>
            <button onClick={() => learn(false)}>Pause</button>
          </>
        ) : left > 0 ? (
          <>
            <p className="soft">
              {left.toLocaleString()} {left === 1 ? "file" : "files"} to get to know, about {duration(left)}. It does this
              by itself while the computer is plugged in and you are away.
            </p>
            <button onClick={() => learn(true)}>Do it now</button>
          </>
        ) : (
          <p className="soft">It has been through all your files.</p>
        )}
        {error && <p className="error small">{error}</p>}
      </div>
    </div>
  )
}

/** Roughly 20 seconds a file on a laptop without a graphics card. */
function duration(files: number) {
  const minutes = Math.ceil(files / 3)
  return minutes < 90 ? `${minutes} min` : `${Math.round(minutes / 60)} hours`
}

type PartProps = { part: MemoryPart; title: string; hint: string; onError: (error: unknown) => void }

function Part({ part, title, hint, onError }: PartProps) {
  const [text, setText] = useState("")
  const [changed, setChanged] = useState(false)
  const typing = useRef(false)

  const change = (next: boolean) => {
    typing.current = next
    setChanged(next)
  }

  // New notes appear by themselves, but never over something the user is typing
  useEffect(() => {
    let alive = true
    const load = () => api.memory(part).then((stored) => alive && !typing.current && setText(stored), onError)
    load()
    const timer = window.setInterval(load, 3000)
    return () => {
      alive = false
      window.clearInterval(timer)
    }
  }, [part, onError])

  const save = () => api.saveMemory(part, text).then(() => change(false), onError)

  return (
    <section>
      <label htmlFor={part}>{title}</label>
      <textarea
        id={part}
        value={text}
        placeholder={hint}
        spellCheck={false}
        onChange={(event) => {
          setText(event.target.value)
          change(true)
        }}
      />
      {changed && (
        <button className="primary" onClick={save}>
          Save
        </button>
      )}
    </section>
  )
}
