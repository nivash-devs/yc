import { useRef, useState } from "react"
import * as api from "./api"
import type { Download, Mind, Status } from "./api"
import Outside from "./Outside"
import Logo from "./Logo"
import { Bar } from "./Sidebar"
import WakingBar, { type Waking } from "./Waking"

export const gigabytes = (bytes: number) => `${(bytes / 1e9).toFixed(1)} GB`

const MINDS: { id: Mind; name: string; about: string }[] = [
  {
    id: "smart",
    name: "Best",
    about: "Writes the better replies. Uses about 6 GB of memory while it writes.",
  },
  {
    id: "fast",
    name: "Fast",
    about: "About three times as fast and a little simpler. Uses about 4 GB. Good for a small laptop.",
  },
]

/** How long it still takes, going by the last while. Nothing while that can't be said yet. */
export function usePace(done: number, total: number) {
  const seen = useRef<{ at: number; done: number; total: number }[]>([])
  const at = performance.now()
  const last = seen.current[seen.current.length - 1]
  // More came in, or it began again
  if (last && (done < last.done || total !== last.total)) seen.current = []
  if (!last || last.done !== done) seen.current = [...seen.current.filter((s) => at - s.at < 180_000), { at, done, total }]
  const first = seen.current[0]
  const newest = seen.current[seen.current.length - 1]
  const took = newest.at - first.at
  return took > 15_000 ? timeLeft(((total - done) * took) / (newest.done - first.done) / 1000) : null
}

/** Without a total after it began, it waits for the internet. */
export type Loading = { mind: Download; done: number; total: number; waits?: boolean; seconds?: number }

/** Downloads what a model still needs and switches to it. */
export function useDownload(onChange: () => void) {
  const [loading, setLoading] = useState<Loading | null>(null)
  const [error, setError] = useState<string | null>(null)
  const speed = useRef<{ at: number; done: number }[]>([])
  /** How long it still takes, going by the last half minute. */
  const left = (done: number, total: number) => {
    const at = performance.now()
    speed.current = [...speed.current.filter((s) => at - s.at < 30_000), { at, done }]
    const [first] = speed.current
    // The first moments say little
    return at - first.at > 4000 && done > first.done ? ((total - done) * (at - first.at)) / (done - first.done) / 1000 : undefined
  }
  const running = useRef<Promise<boolean> | null>(null)
  const load = async (mind: Download) => {
    setError(null)
    speed.current = []
    setLoading({ mind, done: 0, total: 0 })
    let isHere = false
    try {
      await api.useMind(mind, (done, total) => {
        const seconds = total ? left(done, total) : undefined
        setLoading((last) => (total ? { mind, done, total, seconds } : { ...(last ?? { mind, done, total }), waits: true }))
      })
      isHere = true
    } catch (problem) {
      if (problem !== "Paused") setError(String(problem))
    }
    setLoading(null)
    onChange()
    return isHere
  }
  /** Tells if it is here now. Another one that is still coming stops first. */
  const start = async (mind: Download) => {
    if (running.current) {
      await api.pauseDownload()
      await running.current
    }
    running.current = load(mind)
    const isHere = await running.current
    running.current = null
    return isHere
  }
  return { loading, error, start }
}

const timeLeft = (seconds: number) => {
  const minutes = Math.ceil(seconds / 60)
  if (minutes < 2) return "about a minute"
  return minutes < 90 ? `about ${minutes} minutes` : `about ${Math.round(minutes / 60)} hours`
}

export function DownloadBar({ loading }: { loading: Loading }) {
  return (
    <div className="download">
      <Bar value={loading.total ? loading.done / loading.total : 0} />
      <p className="small">
        {loading.waits
          ? "No internet right now. It goes on by itself when it is back."
          : loading.total
            ? `${gigabytes(loading.done)} of ${gigabytes(loading.total)}${loading.seconds ? `, ${timeLeft(loading.seconds)} left` : ""}`
            : "Checking what is missing"}
      </p>
    </div>
  )
}

export default function Speed({ status, waking, onChange }: { status: Status; waking: Waking | null; onChange: () => void }) {
  const { loading: own, error: failed, start } = useDownload(onChange)
  // It goes on when this page is closed
  const loading = own ?? status.coming
  const [switching, setSwitching] = useState<Mind | null>(null)
  const [problem, setProblem] = useState<unknown>(null)
  const error = failed ?? (problem === null ? null : String(problem))
  /** The one before goes on until this one is here. */
  const useOwn = async (id: Mind) => {
    setProblem(null)
    setSwitching(id)
    try {
      if (await start(id)) await api.pickBrain(null)
      onChange()
    } catch (error) {
      setProblem(error)
    }
    setSwitching(null)
  }
  return (
    <div className="panel">
      <h1>Which AI runs it</h1>
      <h2 className="part">On this computer</h2>
      <p className="soft">Free, works without internet, and your files and chats never leave this computer.</p>
      <ul className="minds">
        {MINDS.map(({ id, name, about }) => {
          const left = status.downloads[id]
          // A gigabyte or more means the model itself is missing, not only its small helper
          const missing = left > 1e9
          const isUsed = status.mind === id && !status.brain
          return (
            <li key={id} className={isUsed ? "current" : undefined}>
              <div>
                <h2>{name}</h2>
                <p className="soft">{about}</p>
              </div>
              {loading?.mind === id && left > 0 ? (
                <DownloadBar loading={loading} />
              ) : switching === id || loading?.mind === id ? (
                <p className="small with-logo" role="status">
                  <Logo size={18} motion="think" />
                  Switching to {name}
                </p>
              ) : isUsed && left === 0 && waking ? (
                <div className="download">
                  <WakingBar waking={waking} />
                </div>
              ) : isUsed && left === 0 ? (
                <p className="small">In use</p>
              ) : (
                <button disabled={loading !== null || switching !== null} onClick={() => useOwn(id)}>
                  {missing ? `Download ${gigabytes(left)}` : isUsed ? "Make it faster" : "Use this"}
                </button>
              )}
            </li>
          )
        })}
      </ul>
      <h2 className="part">Smarter, but not on this computer</h2>
      <p className="soft">
        The one you pick answers, writes your replies and keeps the notes about you. For that it gets the parts of your files
        and chats it needs. Up to 60 files a day go to it for the notes.
      </p>
      <Outside onPicked={onChange} onError={setProblem} />
      <div className="updates">
        <h2>Updates</h2>
        {status.fromStore ? (
          <p className="soft">{`You have ${status.version}. New versions come from the Microsoft Store.`}</p>
        ) : (
          <>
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
          </>
        )}
        {status.usage && (
          <>
            <label className="switch">
              <input
                type="checkbox"
                role="switch"
                checked={status.usage === "on"}
                onChange={(event) => api.setUsage(event.target.checked).then(onChange)}
              />
              Count how often it is used
            </label>
            <p className="small">
              Sends how often each part was used and which line of the app broke, under a random number. Never your name,
              files, chats or questions.
            </p>
          </>
        )}
        <p className="row">
          <button className="quiet" onClick={() => api.openPage("privacy")}>
            Privacy
          </button>
          <button className="quiet" onClick={() => api.openPage("report")}>
            Report a problem
          </button>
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
