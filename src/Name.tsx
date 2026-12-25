import { useState } from "react"
import * as api from "./api"

type Props = { name: string; label: string; onChange: () => void; onError: (error: unknown) => void }

/** Saves itself when the user moves on. */
export default function Name({ name, label, onChange, onError }: Props) {
  const [text, setText] = useState(name)
  const save = () => {
    if (text.trim() !== name) api.saveName(text).then(onChange, onError)
  }
  return (
    <form
      className="name"
      onSubmit={(event) => {
        event.preventDefault()
        save()
      }}
    >
      <label htmlFor="name">{label}</label>
      <input
        id="name"
        value={text}
        maxLength={60}
        autoComplete="off"
        spellCheck={false}
        placeholder="Your first name"
        onChange={(event) => setText(event.target.value)}
        onBlur={save}
      />
    </form>
  )
}
