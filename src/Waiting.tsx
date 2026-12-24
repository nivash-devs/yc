import { useEffect, useState } from "react"
import * as api from "./api"
import type { Status } from "./api"

type Props = { beeper: Status["beeper"]; onDraft: (message: string) => void }

/** People who wrote last, each one click away from a drafted reply. */
export default function Waiting({ beeper, onDraft }: Props) {
  const [people, setPeople] = useState<api.Waiting[]>([])

  useEffect(() => {
    let alive = true
    // Not worth an error on the start screen, the chats page shows what is wrong
    api.waiting().then((all) => alive && setPeople(all), () => {})
    return () => {
      alive = false
    }
  }, [beeper.messages, beeper.syncing])

  if (!beeper.connected || people.length === 0) return null
  return (
    <section className="waiting-list">
      <h2>Waiting for your answer</h2>
      <ul>
        {people.map((person) => (
          <li key={person.network + person.title}>
            <div>
              <p className="ellipsis">
                {person.title} <span className="small">{`${person.network}, ${ago(person.time)}`}</span>
              </p>
              <p className="soft ellipsis">{withoutName(person)}</p>
            </div>
            <button onClick={() => onDraft(`Draft a reply to ${person.title} on ${person.network}`)}>Draft a reply</button>
          </li>
        ))}
      </ul>
    </section>
  )
}

/** In a chat with one person the name is already above the message. */
function withoutName({ title, lines }: api.Waiting) {
  const last = lines[lines.length - 1]
  return last.startsWith(`${title}: `) ? last.slice(title.length + 2) : last
}

function ago(time: number) {
  const minutes = Math.max(0, Math.round((Date.now() - time) / 60000))
  if (minutes < 60) return minutes < 2 ? "just now" : `${minutes} min ago`
  const hours = Math.round(minutes / 60)
  if (hours < 24) return `${hours} h ago`
  const days = Math.round(hours / 24)
  return days === 1 ? "yesterday" : `${days} days ago`
}
