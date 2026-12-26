import { useState } from "react"
import * as api from "./api"
import type { Mind, Status } from "./api"
import { Bar } from "./Sidebar"

export const gigabytes = (bytes: number) => `${(bytes / 1e9).toFixed(1)} GB`

const MINDS: { id: Mind; name: string; about: string }[] = [
  {
    id: "fast",
    name: "Fast",
    about: "Answers in seconds on a normal laptop. Uses about 4 GB of memory while it writes.",
  },
  {
    id: "smart",
    name: "Thorough",
    about: "Writes a little better and takes about three times as long. Uses about 6 GB. Good for a strong computer.",
  },
]

/** Without a total after it began, it waits for the internet. */
export type Loading = { mind: Mind; done: number; total: number; waits?: boolean }

/** Downloads what a model still needs and switches to it. */
export function useDownload(onChange: () => void) {
  const [loading, setLoading] = useState<Loading | null>(null)
  const [error, setError] = useState<string | null>(null)
  const start = async (mind: Mind) => {
    setError(null)
    setLoading({ mind, done: 0, total: 0 })
    try {
      await api.useMind(mind, (done, total) =>
        setLoading((last) => (total ? { mind, done, total } : { ...(last ?? { mind, done, total }), waits: true })),
      )
    } catch (problem) {
      if (problem !== "Paused") setError(String(problem))
    }
    setLoading(null)
    onChange()
  }
  return { loading, error, start }
}

export function DownloadBar({ loading }: { loading: Loading }) {
  return (
    <div className="download">
      <Bar value={loading.total ? loading.done / loading.total : 0} />
      <p className="small">
        {loading.waits
          ? "No internet right now. It goes on by itself when it is back."
          : loading.total
            ? `${gigabytes(loading.done)} of ${gigabytes(loading.total)}`
            : "Getting ready"}
      </p>
    </div>
  )
}

export default function Speed({ status, onChange }: { status: Status; onChange: () => void }) {
  const { loading, error, start } = useDownload(onChange)
  return (
    <div className="panel">
      <h1>Speed</h1>
      <p className="soft">Both run on this computer and work without internet. You can switch whenever you like.</p>
      <ul className="minds">
        {MINDS.map(({ id, name, about }) => {
          const left = status.downloads[id]
          // A gigabyte or more means the model itself is missing, not only its small helper
          const missing = left > 1e9
          return (
            <li key={id} className={status.mind === id ? "current" : undefined}>
              <div>
                <h2>{name}</h2>
                <p className="soft">{about}</p>
              </div>
              {loading?.mind === id ? (
                <DownloadBar loading={loading} />
              ) : status.mind === id && left === 0 ? (
                <p className="small">In use</p>
              ) : (
                <button disabled={loading !== null} onClick={() => start(id)}>
                  {missing ? `Download ${gigabytes(left)}` : status.mind === id ? "Make it faster" : "Use this"}
                </button>
              )}
            </li>
          )
        })}
      </ul>
      <div className="updates">
        <h2>Updates</h2>
        <label className="switch">
          <input
            type="checkbox"
            role="switch"
            checked={status.updates}
            onChange={(event) => api.setUpdates(event.target.checked).then(onChange)}
          />
          Look for new versions
        </label>
        <p className="small">
          You have {status.version}. It only asks GitHub for the newest version number and sends nothing about you.
        </p>
      </div>
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </div>
  )
}
