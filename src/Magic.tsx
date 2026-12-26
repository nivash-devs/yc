import { useRef, useState } from "react"
import * as api from "./api"
import type { Status } from "./api"
import { KEY, UNDO_KEY } from "./keys"
import Permissions from "./Permissions"

type Props = { status: Status; onChange: () => void; onError: (error: unknown) => void }

const SAMPLE = "Hi! Are you still coming on Friday? We start at 7 and I need to tell the restaurant how many we are."

/** Teaches Magic Reply on a message that is made up, with the real thing. */
export default function Magic({ status, onChange, onError }: Props) {
  const [text, setText] = useState("")
  const [here, setHere] = useState(false)
  const box = useRef<HTMLTextAreaElement>(null)
  const act = (work: Promise<unknown>) => work.then(onChange, onError)
  const on = status.magic

  return (
    <div className="panel">
      <h1>Magic Reply</h1>
      <p className="soft">
        It works in WhatsApp, Gmail and most other apps. It reads the message on your screen, looks into your files and
        writes the reply where your cursor is. You check it and send it yourself.
      </p>

      {on && <Permissions only={["windows", "voice", "screen"]} onError={onError} />}

      {on && (
        <div className="lesson">
          <p className="lesson-from">Tara</p>
          <p className="lesson-message">{SAMPLE}</p>
          <textarea
            ref={box}
            aria-label="Your reply to Tara"
            placeholder="Click here"
            value={text}
            onChange={(event) => setText(event.target.value)}
            onFocus={() => setHere(true)}
            onBlur={() => setHere(false)}
          />
          <div className="lesson-hint" aria-live="polite">
            {text ? (
              <>
                <p>
                  {text.includes("[")
                    ? "Only you know what goes in the brackets, so it left that to you."
                    : `That's all. ${UNDO_KEY} takes it back.`}
                </p>
                <button
                  className="quiet"
                  onClick={() => {
                    setText("")
                    box.current?.focus()
                  }}
                >
                  Try again
                </button>
              </>
            ) : here ? (
              <p>
                Now tap the right <kbd>{KEY}</kbd> twice, quickly
              </p>
            ) : (
              <p>This one is made up. Click into the reply box to try it.</p>
            )}
          </div>
        </div>
      )}

      <ul className="tips">
        <li>
          Tap right <kbd>{KEY}</kbd> once and a small drawer comes in from the left. Tell it what to write, or let it
          sum up the page or fix your text.
        </li>
        <li>
          Hold right <kbd>{KEY}</kbd> anywhere and talk. Try “open Chrome”, “summarize my recent WhatsApp messages”,
          “tell me my recent emails” or “tell her yes, but only after 8”. Your voice stays on this computer.
        </li>
        <li>Type a few words first and select them, like “yes but at 8”, and the reply says that.</li>
        <li>If you type or switch windows while it writes, it stays out of your way.</li>
        <li>It only looks and listens when you press the key, and it never sends anything.</li>
      </ul>

      <div className="switches">
        <Switch on={on} onChange={(next) => act(api.setMagic(next))}>
          Use Magic Reply, also while this window is closed
        </Switch>
        {on && (
          <Switch on={status.cursor} onChange={(next) => act(api.setCursor(next))}>
            Experiment. Let it move the mouse and click when I ask, like “click the search bar”
          </Switch>
        )}
        <Switch on={status.atLogin} onChange={(next) => act(api.setAtLogin(next))}>
          Start with the computer
        </Switch>
      </div>
    </div>
  )
}

function Switch({ on, onChange, children }: { on: boolean; onChange: (on: boolean) => void; children: string }) {
  return (
    <label className="switch">
      <input type="checkbox" role="switch" checked={on} onChange={(event) => onChange(event.target.checked)} />
      {children}
    </label>
  )
}
