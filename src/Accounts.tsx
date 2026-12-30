import { useCallback, useEffect, useState } from "react"
import * as api from "./api"
import type { Connections, Doing, FoundPlan, MindId, PlanId, Wanted } from "./api"
import { nameOf } from "./Outside"

const ALL: Wanted = { mail: true, calendar: true, files: true }
const KINDS: { id: keyof Wanted; name: string }[] = [
  { id: "mail", name: "Gmail" },
  { id: "calendar", name: "Google Calendar" },
  { id: "files", name: "Google Drive" },
]
export const PLANS: Record<PlanId, { name: string; maker: string; program: string }> = {
  claude: { name: "Claude", maker: "Anthropic", program: "Claude Code" },
  chatgpt: { name: "ChatGPT", maker: "OpenAI", program: "Codex" },
}

type OnError = (error: unknown) => void

const some = (count: number, thing: string) => `${count.toLocaleString()} ${thing}${count === 1 ? "" : "s"}`

/** What is connected, kept fresh while it is on the screen. */
export function useConnections(onError: OnError) {
  const [all, setAll] = useState<Connections | null>(null)
  const load = useCallback(() => api.connections().then(setAll, onError), [onError])
  useEffect(() => {
    load()
    const timer = window.setInterval(load, 2000)
    return () => window.clearInterval(timer)
  }, [load])
  return { all, load }
}

type Props = { all: Connections; brain: MindId | null; load: () => void; onError: OnError }

/** Both ways, for the page with the apps. */
export default function Accounts({ all, brain, load, onError }: Props) {
  const [plan, setPlan] = useState<PlanId | null>(null)
  const act = (work: Promise<unknown>) => work.then(load, onError)
  return (
    <section className="accounts">
      <h2>Gmail, Google Calendar and Drive</h2>
      {all.plan ? <UsedPlan all={all} act={act} /> : !all.google.isConnected && plan && (
        <Plan id={plan} act={act} onOther={() => setPlan(null)} onError={onError} />
      )}
      {(!all.plan || all.google.isConnected) && !plan && (brain ? (
        <p className="soft">
          Google doesn't let apps pass your mails on to {nameOf(brain)}. To connect Google here, switch to Entopia's own AI
          first.
        </p>
      ) : (
        <Google all={all} act={act} onError={onError} />
      ))}
      {!all.plan && !plan && !all.google.isConnected && (
        <p className="small row">
          You pay for Claude or ChatGPT?
          <button className="quiet" onClick={() => setPlan("claude")}>
            Use Claude
          </button>
          <button className="quiet" onClick={() => setPlan("chatgpt")}>
            Use ChatGPT
          </button>
        </p>
      )}
    </section>
  )
}

type Part = { all: Connections; act: (work: Promise<unknown>) => void }

/** Straight from Google, without anyone in between. */
export function Google({ all, act, onError }: Part & { onError: OnError }) {
  const { google } = all
  const [wanted, setWanted] = useState(ALL)
  if (google.isConnected) {
    return (
      <div className="account">
        <div>
          <p>{google.email || "Google"} is connected</p>
          <p className="soft">{progress(google.doing) || held(google.has, google.mails, google.files, google.isRead)}</p>
          {google.doing.error && <p className="error small">{google.doing.error}</p>}
        </div>
        {google.doing.error && (
          <button onClick={() => act(api.connectGoogle(google.has))}>Connect again</button>
        )}
        <Goodbye onYes={() => act(api.disconnect(true))} />
      </div>
    )
  }
  if (google.doing.state === "signing-in") {
    return (
      <div className="account">
        <div>
          <p>Say yes in your browser</p>
          <p className="soft">Pick your account on Google's page and tick every box there. They start off, and without them Entopia can't read anything.</p>
        </div>
        <button onClick={() => act(api.stopConnecting())}>Stop</button>
      </div>
    )
  }
  if (!google.isReady) {
    return (
      <>
        <p className="soft">
          Google hasn't approved Entopia yet. Until then it works with a free key of your own. Make a project in Google
          Cloud, switch on the Gmail, Calendar and Drive APIs, add a client of the type Desktop app and download its file.
        </p>
        <div className="row">
          <button onClick={() => act(api.openPage("google-cloud"))}>Open Google Cloud</button>
          <button className="primary" onClick={() => act(api.addGoogleFile())}>
            Add the file
          </button>
        </div>
      </>
    )
  }
  return (
    <>
      <p className="soft">
        Entopia asks Google directly, with no one in between. It can only read, and what it reads is stored locked on this
        computer.
      </p>
      <Ticks wanted={wanted} onChange={setWanted} />
      <button
        className="primary"
        disabled={!Object.values(wanted).some(Boolean)}
        onClick={() =>
          api.connectGoogle(wanted).catch((error) => {
            if (error !== "Stopped") onError(error)
          })
        }
      >
        Connect Google
      </button>
    </>
  )
}

type PlanProps = { id: PlanId; act: Part["act"]; onOther: () => void; onError: OnError }

/** Through the Claude or ChatGPT the user pays for, one step after the other. */
export function Plan({ id, act, onOther, onError }: PlanProps) {
  const { name, maker, program } = PLANS[id]
  const [found, setFound] = useState<FoundPlan | null>(null)
  const [wanted, setWanted] = useState(ALL)
  const [isBusy, setIsBusy] = useState(true)
  const look = useCallback(() => {
    setIsBusy(true)
    api
      .lookForPlan(id)
      .then((next) => {
        setFound(next)
        if (next.has) setWanted(next.has)
      }, onError)
      .finally(() => setIsBusy(false))
  }, [id, onError])
  useEffect(look, [look])

  const signIn = () => {
    setIsBusy(true)
    api.signInPlan(id).catch(onError).finally(look)
  }
  const instead = (
    <button className="quiet" onClick={onOther}>
      Connect Google instead
    </button>
  )
  const again = <button onClick={look}>Check again</button>

  if (isBusy) return <p className="soft">{found?.isInstalled ? `Asking ${name}` : `Looking for ${name} on this computer`}</p>
  if (!found) return <div className="row">{again}{instead}</div>
  if (!found.isInstalled) {
    return (
      <>
        <p className="soft">
          {maker} lets other apps use your plan through its own free program, {program}. Install it once, then come back.
        </p>
        <div className="row">
          <button className="primary" onClick={() => act(api.openPage(id === "claude" ? "claude-code" : "codex"))}>
            Get {program}
          </button>
          {again}
          {instead}
        </div>
      </>
    )
  }
  if (!found.isSignedIn) {
    return (
      <>
        <p className="soft">{program} is there. Sign in on {maker}'s page, Entopia never sees your password.</p>
        <div className="row">
          <button className="primary" onClick={signIn}>
            Sign in to {name}
          </button>
          {instead}
        </div>
      </>
    )
  }
  const missing = found.has ? KINDS.filter((kind) => !found.has?.[kind.id]) : []
  if (!found.isPaid || missing.length === KINDS.length) {
    return (
      <>
        <p className="soft">
          {found.isPaid
            ? `Google isn't connected in your ${name} yet. Open its settings, go to Connectors and connect Gmail, Calendar and Drive.`
            : `You are signed in to ${name} without a paid plan, so it can't read for Entopia.`}
        </p>
        <div className="row">
          {found.isPaid && (
            <button className="primary" onClick={() => act(api.openPage(id === "claude" ? "claude-connectors" : "chatgpt-connectors"))}>
              Open the settings
            </button>
          )}
          {again}
          {instead}
        </div>
      </>
    )
  }
  return (
    <>
      <p className="soft">
        {name} reads these with your own sign-in. So what it reads goes through {maker} and uses some of your plan. Entopia
        lets it read only, and stores the result locked on this computer.
      </p>
      <Ticks wanted={wanted} off={missing.map((kind) => kind.id)} onChange={setWanted} />
      {missing.length > 0 && (
        <p className="small">
          {missing.map((kind) => kind.name).join(" and ")} {missing.length > 1 ? "are" : "is"} not connected in your {name}.
        </p>
      )}
      {!found.isTested && <p className="small">The way through {name} is new and not tested yet.</p>}
      <div className="row">
        <button
          className="primary"
          disabled={!Object.values(wanted).some(Boolean)}
          onClick={() => act(api.connectPlan(id, wanted))}
        >
          Use my {name}
        </button>
        {instead}
      </div>
    </>
  )
}

export function UsedPlan({ all, act }: Part) {
  const { plan } = all
  if (!plan) return null
  return (
    <div className="account">
      <div>
        <p>{PLANS[plan.id].name} reads for Entopia</p>
        <p className="soft">{progress(plan.doing) || held(plan.has, plan.mails, plan.files, plan.isRead)}</p>
        {plan.doing.error && <p className="error small">{plan.doing.error}</p>}
      </div>
      {plan.doing.error && <button onClick={() => act(api.readAccounts())}>Try again</button>}
      <Goodbye onYes={() => act(api.disconnect(false))} />
    </div>
  )
}

function Ticks({ wanted, off = [], onChange }: { wanted: Wanted; off?: string[]; onChange: (wanted: Wanted) => void }) {
  return (
    <div className="ticks">
      {KINDS.map(({ id, name }) => (
        <label key={id} className={off.includes(id) ? "tick soft" : "tick"}>
          <input
            type="checkbox"
            disabled={off.includes(id)}
            checked={wanted[id]}
            onChange={(event) => onChange({ ...wanted, [id]: event.target.checked })}
          />
          {name}
        </label>
      ))}
    </div>
  )
}

/** Asks once more, because what was read goes too. */
function Goodbye({ onYes }: { onYes: () => void }) {
  const [sure, setSure] = useState(false)
  return (
    <button className="quiet" onClick={() => (sure ? onYes() : setSure(true))}>
      {sure ? "Click again to disconnect and forget it all" : "Disconnect"}
    </button>
  )
}

function progress({ state, what, done, total }: Doing) {
  if (state !== "reading") return ""
  if (what === "mail") return total ? `Reading your mails, week ${done + 1} of ${total}` : done ? `Read ${some(done, "conversation")} so far` : "Reading your mails"
  if (what === "files") return total ? `Read ${done} of ${some(total, "document")} in Drive` : "Reading your documents"
  return "Reading your calendar"
}

function held(has: Wanted, mails: number, files: number, isRead: boolean) {
  const parts = [has.mail && some(mails, "conversation"), has.files && some(files, "document"), has.calendar && "your calendar"]
  const all = parts.filter(Boolean)
  const list = all.length > 1 ? `${all.slice(0, -1).join(", ")} and ${all[all.length - 1]}` : all[0]
  return isRead ? `It has ${list}` : "It starts reading in a moment"
}
