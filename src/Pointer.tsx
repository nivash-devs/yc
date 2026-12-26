import { useEffect, useState } from "react"
import { listen } from "@tauri-apps/api/event"

/** The ring around the mouse while it goes somewhere by itself. */
export default function Pointer() {
  const [state, setState] = useState("gone")

  useEffect(() => {
    document.documentElement.classList.add("see-through")
    const heard = listen<string>("point", ({ payload }) => setState(payload))
    return () => {
      heard.then((off) => off())
    }
  }, [])

  return <div className={`pointer ${state}`} />
}
