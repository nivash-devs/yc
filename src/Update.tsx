import { useState } from "react"
import * as api from "./api"
import Logo from "./Logo"
import { Bar } from "./Sidebar"

/** Only there if a newer version is out. */
export default function Update({ version, onError }: { version: string; onError: (error: unknown) => void }) {
  const [done, setDone] = useState<number | null>(null)
  const install = () => {
    setDone(0)
    api
      .installUpdate((loaded, total) => setDone(loaded / total))
      .catch((error) => {
        setDone(null)
        onError(error)
      })
  }
  return (
    <section className="update">
      {done === null ? (
        <>
          <p>Entopia {version} is out</p>
          <button onClick={install}>Update</button>
        </>
      ) : (
        <>
          <p className="with-logo">
            <Logo size={18} motion="think" />
            {done < 1 ? "Getting it" : "Opening again in a moment"}
          </p>
          <Bar value={done} />
        </>
      )}
    </section>
  )
}
