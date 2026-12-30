import { useCallback, useEffect, useState } from "react"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"
import type { BrowserState } from "./api"
import { Switch } from "./Magic"

type OnError = (error: unknown) => void

const NONE: BrowserState = { open: [], known: [], mayUseSites: false, byItself: true, asking: null }

/** The browsers with the extension, as it changes. */
export function useBrowser(onError: OnError) {
  const [browser, setBrowser] = useState(NONE)
  const load = useCallback(() => api.browserState().then(setBrowser, onError), [onError])
  useEffect(() => {
    load()
    const changed = listen("browser", load)
    return () => {
      changed.then((off) => off())
    }
  }, [load])
  return [browser, load] as const
}

/** Comes up wherever the user is, because the browser is waiting for it. */
export function Asking({ browser, onError }: { browser: BrowserState; onError: OnError }) {
  if (!browser.asking) return null
  const [name, code] = browser.asking
  const answer = (yes: boolean) => api.allowBrowser(code, yes).catch(onError)
  return (
    <section className="browser-asks" role="alertdialog" aria-label={`${name} wants to connect`}>
      <div>
        <h2>{name} wants to connect</h2>
        <p>Does it show {code}? If you didn't start this, press No.</p>
      </div>
      <button onClick={() => answer(false)}>No</button>
      <button className="primary" onClick={() => answer(true)}>
        Allow
      </button>
    </section>
  )
}

const NAMES: Record<api.AssistantId, [name: string, where: string]> = {
  claude: ["Claude", "the Claude app"],
  chatgpt: ["ChatGPT", "the ChatGPT app and Codex"],
  gemini: ["Gemini", "Gemini CLI"],
  grok: ["Grok", "Grok Build"],
}

/** The AIs the user already has can use the same browser. */
function Assistants({ onError }: { onError: OnError }) {
  const [all, setAll] = useState<api.Assistant[]>([])
  const [said, setSaid] = useState("")
  const load = useCallback(() => api.assistants().then(setAll, onError), [onError])
  useEffect(() => {
    load()
  }, [load])
  const connect = (id: api.AssistantId, on: boolean) =>
    api.connectAssistant(id, on).then(() => {
      setSaid(`Close ${NAMES[id][0]} and open it again, then it knows.`)
      load()
    }, onError)
  return (
    <div className="assistants">
      <h3>Use it from your other AIs</h3>
      <p className="soft">What they open and read goes to that AI. Signing in, paying and sending stay yours.</p>
      <ul>
        {all.map(({ id, isHere, isOn }) => (
          <li key={id}>
            <div>
              <strong>{NAMES[id][0]}</strong>
              <span className="soft">{isHere ? `In ${NAMES[id][1]}` : `Needs ${NAMES[id][1]} on this computer`}</span>
            </div>
            {(isHere || isOn) && (
              <button className="quiet" onClick={() => connect(id, !isOn)}>
                {isOn ? "Disconnect" : "Connect"}
              </button>
            )}
          </li>
        ))}
      </ul>
      <p className="soft" aria-live="polite">
        {said}{" "}
        <button
          className="quiet"
          onClick={() => api.copySetup().then(() => setSaid("Copied. Paste it where that AI keeps its MCP servers."), onError)}
        >
          Copy the setup for another one
        </button>
      </p>
    </div>
  )
}

/** On the page with the apps. */
export default function Browser({ onError }: { onError: OnError }) {
  const [browser, reload] = useBrowser(onError)
  const [isAdding, setIsAdding] = useState(false)
  const isOpen = browser.open.length > 0
  const isKnown = browser.known.length > 0
  return (
    <section className="browser">
      <h2>Entopia for Chrome</h2>
      <p className="soft">
        {isOpen
          ? browser.mayUseSites
            ? `${browser.open.join(" and ")} is connected. Ask a question or say what to do on a website, like “find me running shoes on Amazon”.`
            : `${browser.open.join(" and ")} is connected. Open Entopia there and press Allow websites.`
          : isKnown
            ? `${browser.known.join(" and ")} connects by itself when you open it.`
            : "Free web search in your own browser. Only your question goes to the search engine. Your files stay here."}
      </p>
      {isKnown && (
        <Switch on={browser.byItself} onChange={(next) => api.setWeb(next).then(reload, onError)}>
          Look on the web by itself when a question isn't about me
        </Switch>
      )}
      {isKnown ? (
        <button className="quiet" onClick={() => api.forgetBrowser().catch(onError)}>
          Disconnect
        </button>
      ) : (
        !isAdding && <button onClick={() => setIsAdding(true)}>Add it to Chrome</button>
      )}
      {!isKnown && isAdding && (
        <ol className="browser-steps">
          <li>
            Open <kbd>chrome://extensions</kbd> in Chrome and turn on Developer mode at the top right.
          </li>
          <li>
            Drag the folder in there.{" "}
            <button className="quiet" onClick={() => api.showExtension().catch(onError)}>
              Show the folder
            </button>
          </li>
          <li>Click the Entopia icon in Chrome and press Connect. Then allow websites.</li>
        </ol>
      )}
      {isKnown && <Assistants onError={onError} />}
    </section>
  )
}
