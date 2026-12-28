import { useCallback, useEffect, useState } from "react"
import * as api from "./api"
import type { Permission } from "./api"
import { isMac } from "./keys"

type Props = { only?: string[]; onError: (error: unknown) => void }

/** What a Mac asks for before an app may read chats or listen. Gone once all of it is given. */
export default function Permissions({ only, onError }: Props) {
  const [all, setAll] = useState<Permission[]>([])
  const load = useCallback(() => api.permissions().then(setAll, onError), [onError])

  useEffect(() => {
    if (!isMac) return
    load()
    // The user comes back from the settings of the system
    const timer = window.setInterval(load, 2000)
    return () => window.clearInterval(timer)
  }, [load])

  const missing = all.filter((p) => !p.given && (!only || only.includes(p.id)))
  if (missing.length === 0) return null
  return (
    <section className="permissions">
      <h2>Your Mac asks for your OK first</h2>
      <ul className="apps">
        {missing.map((permission) => (
          <li key={permission.id}>
            <div>
              <h2>{permission.name}</h2>
              <p className="soft">{permission.about}</p>
            </div>
            <button onClick={() => api.askPermission(permission.id).then(load, onError)}>Allow</button>
          </li>
        ))}
      </ul>
      <p className="small">Switch Entopia on in the page that opens. If your Mac asks to reopen Entopia, say yes.</p>
    </section>
  )
}
