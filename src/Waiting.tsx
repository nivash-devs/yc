import { useCallback, useEffect, useRef, useState } from "react"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"
import { when } from "./Cards"

type Props = { onError: (error: unknown) => void; canWrite: boolean }

/** Today's meetings and everyone who waits for an answer, with the reply already written. */
export default function Waiting({ onError, canWrite }: Props) {
  const [people, setPeople] = useState<api.Waiting[]>([])
  const [meetings, setMeetings] = useState<api.Meeting[]>([])

  const load = useCallback(() => {
    // Not worth an error on the start screen, the chats page shows what is wrong
    api.waiting().then(setPeople, () => {})
    api.today().then(setMeetings, () => {})
  }, [])

  useEffect(() => {
    load()
    const timer = window.setInterval(load, 30000)
    const changed = listen("changed", load)
    return () => {
      window.clearInterval(timer)
      changed.then((off) => off())
    }
  }, [load])

  return (
    <>
      {meetings.length > 0 && (
        <section className="today">
          <h2>Today</h2>
          <ul>
            {meetings.map((meeting) => (
              <li key={`${meeting.start} ${meeting.title}`}>
                <time>{meeting.all_day ? "All day" : `${clock(meeting.start)} to ${clock(meeting.end)}`}</time>
                <span>{meeting.title}</span>
                {meeting.place && <span className="small ellipsis">{meeting.place}</span>}
              </li>
            ))}
          </ul>
        </section>
      )}
      {people.length > 0 && (
        <section className="waiting-list">
          <h2>Waiting for your answer</h2>
          <ul>
            {people.map((person) => (
              <Person
                key={`${person.id} ${person.time}`}
                person={person}
                canWrite={canWrite}
                onChange={load}
                onError={onError}
              />
            ))}
          </ul>
        </section>
      )}
    </>
  )
}

type PersonProps = { person: api.Waiting; canWrite: boolean; onChange: () => void; onError: (error: unknown) => void }

function Person({ person, canWrite, onChange, onError }: PersonProps) {
  const [text, setText] = useState(person.reply)
  const [notes, setNotes] = useState("")
  const [isBusy, setIsBusy] = useState(false)
  const [told, setTold] = useState("")
  const box = useRef<HTMLTextAreaElement>(null)
  const { id, app, asks, hint, sources } = person

  // A reply that was just written, but never over what the user types
  useEffect(() => {
    if (document.activeElement !== box.current) setText(person.reply)
  }, [person.reply])
  useEffect(() => {
    if (!box.current) return
    box.current.style.height = "auto"
    box.current.style.height = `${box.current.scrollHeight + 2}px`
  }, [text])

  const act = async (work: () => Promise<unknown>) => {
    setIsBusy(true)
    setTold("")
    try {
      await work()
      onChange()
    } catch (error) {
      onError(error)
    }
    setIsBusy(false)
  }
  const write = (said: string) => act(() => api.writeReply(id, said).then(() => setNotes("")))
  const put = () => act(async () => setTold(await api.putReply(id, text)))
  const copy = () => act(() => navigator.clipboard.writeText(text).then(() => setTold("Copied")))
  const save = () => text.trim() && text !== person.reply && api.changeReply(id, text).then(onChange, onError)

  return (
    <li>
      <header>
        <h3 className="ellipsis">{person.name}</h3>
        <span className="small">{`${app}, ${ago(person.time)}`}</span>
      </header>
      {person.subject && <p className="subject">{person.subject}</p>}
      <div className="said">
        {person.lines.map((line, i) => (
          <p key={i}>
            {line.who && <strong>{line.who}</strong>}
            <time>{when(line.time)}</time>
            <span>{line.text}</span>
          </p>
        ))}
      </div>
      {hint && <p className="hint">{hint}</p>}

      {person.reply ? (
        <>
          <textarea
            ref={box}
            value={text}
            rows={1}
            aria-label={`Your reply to ${person.name}`}
            onChange={(event) => setText(event.target.value)}
            onBlur={save}
          />
          {sources.length > 0 && <p className="small">From {sources.join(", ")}</p>}
          <div className="row">
            <button className="primary" disabled={isBusy || !text.trim()} onClick={put}>
              Put it in {app}
            </button>
            <button disabled={isBusy} onClick={copy}>
              Copy
            </button>
            <button className="quiet" disabled={isBusy} onClick={() => act(() => api.skipReply(id))}>
              Not now
            </button>
          </div>
        </>
      ) : (
        <form
          className="row"
          onSubmit={(event) => {
            event.preventDefault()
            write(notes)
          }}
        >
          {asks === "yes" && (
            <>
              <button type="button" disabled={isBusy} onClick={() => write("yes")}>
                Yes
              </button>
              <button type="button" disabled={isBusy} onClick={() => write("no")}>
                No
              </button>
            </>
          )}
          <input
            value={notes}
            disabled={isBusy || !canWrite}
            placeholder={asks ? "Only you know this, say it in a few words" : "Say what to answer, or let it decide"}
            aria-label={`What to answer ${person.name}`}
            onChange={(event) => setNotes(event.target.value)}
          />
          <button className="primary" disabled={isBusy || !canWrite || (asks !== null && !notes.trim())}>
            {isBusy ? "Writing" : "Write it"}
          </button>
          <button type="button" className="quiet" disabled={isBusy} onClick={() => act(() => api.skipReply(id))}>
            Not now
          </button>
        </form>
      )}
      {told && (
        <p className="small" role="status">
          {told}
        </p>
      )}
    </li>
  )
}

function clock(time: number) {
  return new Date(time).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
}

function ago(time: number) {
  const minutes = Math.max(0, Math.round((Date.now() - time) / 60000))
  if (minutes < 60) return minutes < 2 ? "just now" : `${minutes} min ago`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours} h ago`
  const days = Math.round(hours / 24)
  return days === 1 ? "yesterday" : `${days} days ago`
}
