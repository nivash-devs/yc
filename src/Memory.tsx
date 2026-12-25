import { useEffect, useRef, useState } from "react"
import * as api from "./api"
import type { MemoryPart, Status } from "./api"
import Name from "./Name"
import { Bar } from "./Sidebar"

type Props = { status: Status; onChange: () => void; onError: (error: unknown) => void }

export default function Memory({ status, onChange, onError }: Props) {
  const { running, current, done, left, error } = status.learning
  const learn = (start: boolean) => api.learn(start).then(onChange, onError)

  return (
    <div className="panel">
      <h1>What it knows about you</h1>
      <p className="soft">
        This stays on your computer. It is used in every chat, and you can change or delete any of it.
      </p>

      <Name name={status.name} label="Your name" onChange={onChange} onError={onError} />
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
      <Part part="about" title="Learned from your files" hint="Empty until it has read your files." onError={onError} />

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
              {left.toLocaleString()} {left === 1 ? "file" : "files"} to get to know. It does this by itself while the
              computer is plugged in and you are away.
            </p>
            <button onClick={() => learn(true)}>Do it now</button>
          </>
        ) : (
          <p className="soft">It has been through all your files.</p>
        )}
        {error && <p className="error small">{error}</p>}
      </div>

      <Everything onChange={onChange} onError={onError} />
    </div>
  )
}

/** Two clicks, because it can not be undone. */
function Everything({ onChange, onError }: Omit<Props, "status">) {
  const [sure, setSure] = useState(false)
  const forget = () => {
    if (!sure) return setSure(true)
    api.forgetEverything().then(() => {
      setSure(false)
      onChange()
    }, onError)
  }
  return (
    <div className="learn">
      <p className="soft">
        Delete all it has read, every chat with it and everything it knows about you. Your own files stay where they
        are. This can't be undone.
      </p>
      <button onClick={forget}>{sure ? "Click again to delete everything" : "Delete everything"}</button>
      {sure && (
        <button className="quiet" onClick={() => setSure(false)}>
          Keep it
        </button>
      )}
    </div>
  )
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
