import { useState } from "react"
import * as api from "./api"
import type { Status } from "./api"

type Props = { beeper: Status["beeper"]; onChange: () => void; onError: (error: unknown) => void }

export default function Connect({ beeper, onChange, onError }: Props) {
  const [token, setToken] = useState("")
  const [working, setWorking] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)

  const run = async (work: Promise<void>) => {
    setWorking(true)
    setProblem(null)
    try {
      await work
      setToken("")
      onChange()
    } catch (error) {
      setProblem(String(error))
    }
    setWorking(false)
  }

  return (
    <div className="panel">
      <h1>Your chats</h1>
      <p className="soft">
        WhatsApp, Discord, Instagram, Telegram and more come in through Beeper, a free app that joins them. It only reads.
        It can't send anything, and your messages stay on this computer.
      </p>

      {beeper.connected ? (
        <section>
          <h2>{beeper.networks.length ? beeper.networks.join(", ") : "Connected"}</h2>
          <p>
            {beeper.messages.toLocaleString()} messages from {beeper.chats.toLocaleString()} chats
            {beeper.syncing && ". Reading new ones"}
          </p>
          <p className="soft">
            It reads the 100 chats you used last and looks for new messages every two minutes. Beeper has to be open for
            that.
          </p>
          {beeper.error && (
            <p className="error" role="alert">
              {beeper.error}
            </p>
          )}
          <button disabled={working} onClick={() => run(api.disconnectBeeper())}>
            {working ? "Disconnecting" : "Disconnect and forget the messages"}
          </button>
        </section>
      ) : (
        <ol className="steps">
          <li>
            <p>Install Beeper, sign up and add your chat apps there.</p>
            <button onClick={() => api.getBeeper().catch(onError)}>Get Beeper</button>
          </li>
          <li>
            <p>
              In Beeper open Settings, then Integrations. In some versions it is called Developers. Turn on the Desktop API
              and press + to make a token.
            </p>
          </li>
          <li>
            <label htmlFor="token">Paste the token here.</label>
            <form
              className="token"
              onSubmit={(event) => {
                event.preventDefault()
                run(api.connectBeeper(token))
              }}
            >
              <input
                id="token"
                type="password"
                autoComplete="off"
                value={token}
                onChange={(event) => setToken(event.target.value)}
              />
              <button type="submit" className="primary" disabled={working || !token.trim()}>
                {working ? "Connecting" : "Connect"}
              </button>
            </form>
            {problem && (
              <p className="error" role="alert">
                {problem}
              </p>
            )}
          </li>
        </ol>
      )}
      {beeper.connected && problem && (
        <p className="error" role="alert">
          {problem}
        </p>
      )}
      <p className="small">
        WhatsApp and Discord don't officially support apps like Beeper, so there is a small risk that they restrict an
        account that uses it.
      </p>
    </div>
  )
}
