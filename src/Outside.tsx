import { useEffect, useState } from "react"
import { listen } from "@tauri-apps/api/event"
import * as api from "./api"
import type { MindId, OutsideState, Page } from "./api"

type Big = { id: MindId; name: string; about: string; /** Where to get a key, if it needs one */ keys?: Page }

const BIG: Big[] = [
  { id: "chatgpt", name: "ChatGPT", about: "Sign in with your own account, no key needed. OpenAI doesn't say yet if free accounts work here, so just try it." },
  {
    id: "gemini",
    name: "Gemini",
    about: "Free with a key from Google, which an adult has to get. On the free one, people at Google may read what it gets and train on it.",
    keys: "gemini-key",
  },
  {
    id: "claude",
    name: "Claude",
    about: "Needs a key from Anthropic and costs a little for every use. A Claude plan doesn't work here, because Anthropic doesn't allow that in other apps.",
    keys: "claude-key",
  },
  { id: "grok", name: "Grok", about: "Needs a key from xAI and costs a little for every use.", keys: "grok-key" },
  { id: "deepseek", name: "DeepSeek", about: "Needs a key and costs very little for every use. Keeps what it gets in China.", keys: "deepseek-key" },
  { id: "kimi", name: "Kimi", about: "Needs a key from Moonshot and costs a little for every use.", keys: "kimi-key" },
]

export const nameOf = (id: MindId) => BIG.find((big) => big.id === id)?.name ?? id

type OnError = (error: unknown) => void

/** Which of the bigger AIs are connected, and which one writes. */
function useOutside(onError: OnError) {
  const [state, setState] = useState<OutsideState | null>(null)
  useEffect(() => {
    const load = () => api.outside().then(setState, onError)
    load()
    const changed = listen("outside", load)
    return () => {
      changed.then((off) => off())
    }
  }, [onError])
  return state
}

type Props = {
  /** After one was picked and works */
  onPicked: (id: MindId) => void
  onError: OnError
}

/** All of them. Connecting one picks it, and from then on it runs everything. */
export default function Outside({ onPicked, onError }: Props) {
  const state = useOutside(onError)
  const [open, setOpen] = useState<MindId | null>(null)
  /** Has to wait until the user lets go of Google */
  const [wanted, setWanted] = useState<MindId | null>(null)
  if (!state) return null
  const pick = async (id: MindId, leavesGoogle = false) => {
    if (state.google && !leavesGoogle) return setWanted(id)
    await api.pickBrain(id, leavesGoogle)
    setWanted(null)
    setOpen(null)
    onPicked(id)
  }
  return (
    <div className="outside">
      {BIG.map((big) => (
        <Row
          key={big.id}
          big={big}
          state={state}
          isOpen={open === big.id}
          onOpen={() => setOpen(big.id)}
          onPick={() => pick(big.id)}
          onError={onError}
        >
          {wanted === big.id && (
            <div className="leave-google">
              <p>
                Your Google account is connected, and Google doesn't let apps pass your mails on to {big.name}. Entopia has to
                disconnect it and forget those mails first.
              </p>
              <div className="row">
                <button className="primary" onClick={() => pick(big.id, true).catch(onError)}>
                  Disconnect Google and use {big.name}
                </button>
                <button className="quiet" onClick={() => setWanted(null)}>
                  Leave it as it is
                </button>
              </div>
            </div>
          )}
        </Row>
      ))}
    </div>
  )
}

type RowProps = {
  big: Big
  state: OutsideState
  isOpen: boolean
  onOpen: () => void
  onPick: () => Promise<void>
  onError: OnError
  children: React.ReactNode
}

function Row({ big: { id, name, about, keys }, state, isOpen, onOpen, onPick, onError, children }: RowProps) {
  const [isBusy, setIsBusy] = useState(false)
  const [key, setKey] = useState("")
  const [problem, setProblem] = useState("")
  const isConnected = state.connected.includes(id)
  const isUsed = state.brain === id
  const connect = (work: Promise<void>) => {
    setProblem("")
    setIsBusy(true)
    work
      .then(() => {
        setKey("")
        return onPick()
      })
      .catch((error) => error !== "Stopped" && setProblem(String(error)))
      .finally(() => setIsBusy(false))
  }
  return (
    <div className={isUsed ? "mind current" : "mind"}>
      <div>
        <h3>{name}</h3>
        <p className="soft">
          {isBusy && !keys ? "Say yes in your browser, then come back here." : isConnected && id === "chatgpt" ? `Uses your ChatGPT plan${state.email && `, ${state.email}`}` : about}
        </p>
        {keys && isOpen && !isConnected && (
          <form
            onSubmit={(event) => {
              event.preventDefault()
              connect(api.connectKey(id, key))
            }}
          >
            <button type="button" onClick={() => api.openPage(keys).catch(onError)}>
              Get a key
            </button>
            <input
              type="password"
              autoComplete="off"
              autoFocus
              value={key}
              onChange={(event) => setKey(event.target.value)}
              placeholder="Paste the key"
              aria-label={`Key for ${name}`}
            />
            <button className="primary" disabled={!key.trim() || isBusy}>
              {isBusy ? "Checking" : "Connect"}
            </button>
          </form>
        )}
        {problem && (
          <p className="error small" role="alert">
            {problem}
          </p>
        )}
        {children}
      </div>
      <div className="row">
        {isUsed && <p className="small">In use</p>}
        {isConnected && !isUsed && <button onClick={() => connect(Promise.resolve())}>Use {name}</button>}
        {isConnected && (
          <button className="quiet" onClick={() => api.disconnectOutside(id).catch(onError)}>
            Disconnect
          </button>
        )}
        {!isConnected && !keys && (isBusy ? (
          <button onClick={() => api.stopChatgpt().catch(onError)}>Stop</button>
        ) : (
          <button className="primary" onClick={() => connect(api.connectChatgpt())}>
            Continue with ChatGPT
          </button>
        ))}
        {!isConnected && keys && !isOpen && <button onClick={onOpen}>Use {name}</button>}
      </div>
    </div>
  )
}
