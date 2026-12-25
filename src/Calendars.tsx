import { useCallback, useEffect, useState } from "react"
import * as api from "./api"
import type { Calendar } from "./api"
import { isMac } from "./keys"

const PLACES = [
  {
    name: "Google",
    how: "Open Google Calendar on the web, then Settings, click your calendar on the left, and copy Secret address in iCal format.",
  },
  {
    name: "Outlook",
    how: "Open Outlook on the web, then Settings, Calendar, Shared calendars. Publish a calendar with all details and copy the ICS link.",
  },
  {
    name: "iCloud",
    how: "Open Calendar on iCloud.com, click the person next to your calendar, switch on Public Calendar and copy the link. Anyone with that link can see it.",
  },
]

/** Calendars come in by their own private link, so no password is needed. */
export default function Calendars({ onError }: { onError: (error: unknown) => void }) {
  const [all, setAll] = useState<Calendar[]>([])
  const [link, setLink] = useState("")
  const [at, setAt] = useState(0)
  const [isBusy, setIsBusy] = useState(false)
  const load = useCallback(() => api.calendars().then(setAll, onError), [onError])
  useEffect(() => {
    load()
  }, [load])

  const add = async (place: string) => {
    setIsBusy(true)
    try {
      await api.addCalendar(place)
      setLink("")
      await load()
    } catch (error) {
      onError(error)
    }
    setIsBusy(false)
  }

  return (
    <section className="calendars">
      <h2>Your calendar</h2>
      <p className="soft">It shows today's meetings and tells you if you are free when someone asks.</p>
      {all.length > 0 && (
        <ul className="stored">
          {all.map((calendar) => (
            <li key={calendar.place}>
              <p>
                {calendar.name}
                {calendar.error && <span className="error small"> {calendar.error}</span>}
              </p>
              <button className="quiet" onClick={() => api.forgetCalendar(calendar.place).then(load, onError)}>
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
      {isMac && !all.some((calendar) => calendar.place === "mac") && (
        <button disabled={isBusy} onClick={() => add("mac")}>
          Use my Mac's calendar
        </button>
      )}
      <div className="tabs" role="tablist">
        {PLACES.map((place, i) => (
          <button key={place.name} role="tab" aria-selected={i === at} onClick={() => setAt(i)}>
            {place.name}
          </button>
        ))}
      </div>
      <p className="small">{PLACES[at].how}</p>
      <form
        className="row"
        onSubmit={(event) => {
          event.preventDefault()
          add(link)
        }}
      >
        <input
          value={link}
          placeholder="Paste the link here"
          aria-label="Link of your calendar"
          spellCheck={false}
          onChange={(event) => setLink(event.target.value)}
        />
        <button className="primary" disabled={isBusy || !link.trim()}>
          {isBusy ? "Reading" : "Add"}
        </button>
      </form>
      <p className="small">The link stays locked on this computer. It is only used to read your calendar.</p>
    </section>
  )
}
