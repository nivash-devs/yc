import { useEffect, useState } from "react"
import { listen } from "@tauri-apps/api/event"

type Note = { state: "reading" | "waking" | "writing" | "done" | "problem"; text: string; sources: string[] }

/** The small note beside the box Magic Reply is writing in. */
export default function Pill() {
  const [note, setNote] = useState<Note | null>(null)
  useEffect(() => {
    document.title = "Magic Reply"
    document.documentElement.classList.add("see-through")
    const heard = listen<Note>("note", (event) => setNote(event.payload))
    return () => {
      heard.then((off) => off())
    }
  }, [])

  if (!note) return null
  const [first, ...others] = note.sources
  return (
    <div className="pill-place">
      <div className={`pill ${note.state}`} role="status">
        <span className="pill-mark" />
        <span>{note.text}</span>
        {first && (
          <span className="pill-source">
            <span className="ellipsis">{first}</span>
            {others.length > 0 && <span>+{others.length}</span>}
          </span>
        )}
      </div>
    </div>
  )
}
