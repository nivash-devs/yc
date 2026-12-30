import { useEffect, useState } from "react"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"

export type Waking = { began: number; usual: number }

const from = (now: api.Waking | null): Waking | null =>
  now && { began: performance.now() - now.passed, usual: now.usual }

/** Is there while the AI wakes up. Until then every question waits. */
export function useWaking() {
  const [waking, setWaking] = useState<Waking | null>(null)
  useEffect(() => {
    let isTold = false
    const told = listen<api.Waking | null>("waking", ({ payload }) => {
      isTold = true
      setWaking(from(payload))
    })
    // It may have begun before this window was there
    told.then(api.waking).then((now) => !isTold && setWaking(from(now)), () => {})
    return () => {
      told.then((off) => off())
    }
  }, [])
  return waking
}

/** The last bit slows down, so a bar that was too quick never stands still at the end. */
const share = (passed: number, usual: number) => {
  const part = passed / usual
  return part < 0.9 ? part : 1 - 0.1 * Math.exp((0.9 - part) / 0.3)
}

function left(ms: number) {
  const seconds = ms / 1000
  if (seconds > 90) return `about ${Math.ceil(seconds / 60)} minutes left`
  if (seconds > 5) return `about ${Math.ceil(seconds / 5) * 5} seconds left`
  return seconds > 0 ? "a few seconds left" : "almost there"
}

export default function WakingBar({ waking }: { waking: Waking }) {
  const [now, setNow] = useState(() => performance.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(performance.now()), 250)
    return () => window.clearInterval(timer)
  }, [])
  const passed = Math.max(0, now - waking.began)
  const part = share(passed, waking.usual)
  return (
    <div className="wake">
      <p>Waking up the AI, {left(waking.usual - passed)}</p>
      <div
        className="bar"
        role="progressbar"
        aria-label="Waking up the AI"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(part * 100)}
      >
        <div style={{ width: `${part * 100}%` }} />
      </div>
    </div>
  )
}
