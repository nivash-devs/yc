import { useEffect, useRef, useState } from "react"
import * as api from "./api"
import type { Download, PlanId, Status } from "./api"
import { Google, Plan, PLANS, UsedPlan, useConnections } from "./Accounts"
import Apps from "./Apps"
import Logo from "./Logo"
import Name from "./Name"
import Outside from "./Outside"
import { DownloadBar, gigabytes, useDownload } from "./Speed"
import { Practice, Stones } from "./Stones"

type Step = "hello" | "trust" | "pick" | "plan" | "account" | "chats" | "wait"
type Props = {
  status: Status
  /** It worked before, and then the user let go of the AI that wrote */
  wasReady: boolean
  onChange: () => void
}

/** What the user said about their files, so a restart during the download doesn't ask again */
const CHOICE = "choice"

/** First the name, then who may see the files. The answer decides which AI runs everything. */
export default function Setup({ status, wasReady, onChange }: Props) {
  const { modelsReady, mind, brain, isSetUp } = status
  const { loading, error, start } = useDownload(onChange)
  const [problem, setProblem] = useState<string | null>(null)
  const [step, setStep] = useState<Step>(() => {
    if (!isSetUp) return "hello"
    return !wasReady && (brain || localStorage.getItem(CHOICE) === "own") ? "wait" : "trust"
  })
  const [plan, setPlan] = useState<PlanId | null>(null)
  const [isConnected, setIsConnected] = useState(false)
  const [counts, setCounts] = useState(status.usage !== "off")
  const { fail } = useRef({ fail: (e: unknown) => setProblem(String(e)) }).current
  /** What this choice still needs. A bigger AI writes elsewhere, but the search stays here. */
  const [needs, setNeeds] = useState<Download | null>(null)
  // It starts by itself, unless that could cost money
  const [metered, setMetered] = useState<boolean | null>(null)
  const begin = (what: Download) => {
    setNeeds(what)
    api.isMetered().then(
      (costs) => {
        setMetered(costs)
        if (!costs) start(what)
      },
      () => setMetered(true),
    )
  }
  const begun = useRef(false)
  useEffect(() => {
    if (step !== "wait" || modelsReady || begun.current) return
    begun.current = true
    if (needs === null) begin(brain ? "search" : mind)
  })
  // Google only lets strangers in after its review, so the Store version leaves the accounts out until then
  const skipsAccounts = status.fromStore
  const go = (next: Step) => {
    setProblem(null)
    setStep(next)
    // Reading needs no AI, so it starts while that downloads
    if (step === "hello" && !status.everything) api.readEverything().then(onChange, fail)
    if (step === "hello" && status.usage) api.setUsage(counts).then(onChange, fail)
    if (next === "wait") api.finishSetup().then(onChange, fail)
  }
  /** Whoever was set up before only had to choose again. */
  const settle = (choice: "own" | "big", next: Step) => {
    localStorage.setItem(CHOICE, choice)
    begun.current = true
    begin(choice === "own" ? mind : "search")
    go(isSetUp ? "wait" : next)
  }
  const keepHere = async () => {
    if (brain) await api.pickBrain(null)
    settle("own", skipsAccounts ? "chats" : "plan")
  }
  const choose = (next: PlanId | null) => {
    setPlan(next)
    go("account")
  }
  const next: Step = step === "hello" ? "trust" : step === "chats" ? "wait" : "chats"
  const beforeChats: Step = brain ? "pick" : skipsAccounts ? "trust" : "plan"
  const back = { hello: null, trust: isSetUp ? null : "hello", pick: "trust", plan: "trust", account: "plan", chats: beforeChats, wait: null }[step] as Step | null
  // While it is paused, the stones keep what they had
  const part = useRef(0)
  if (loading?.total) part.current = loading.done / loading.total
  // Connecting is the main thing there until it is done
  const isOptional = step === "plan" || (step === "account" && !isConnected)
  // Those two go on by themselves once something is chosen
  const hasNext = step !== "wait" && step !== "trust" && (step !== "pick" || brain !== null)
  const size = status.downloads[mind]

  return (
    <main className="setup" data-step={step}>
      <div className="setup-steps" key={step}>
        {step !== "wait" && <Logo size={48} />}
        {step === "hello" && (
          <>
            <h1>It reads your files, then writes your replies</h1>
            <p className="soft">Press Start and it reads all your files by itself, right here on this computer.</p>
            <Name name={status.name} label="What should it call you?" onChange={onChange} onError={fail} />
            {status.usage && (
              <label className="switch usage">
                <input type="checkbox" role="switch" checked={counts} onChange={(event) => setCounts(event.target.checked)} />
                <span>
                  Count how often it is used
                  <span className="small">Never your name, files, chats or questions.</span>
                </span>
              </label>
            )}
          </>
        )}
        {step === "trust" && (
          <>
            <h1>{status.name ? `${status.name}, how private should your files stay?` : "How private should your files stay?"}</h1>
            <div className="choices">
              <button onClick={() => keepHere().catch(fail)}>
                <strong>Keep everything on this computer</strong>
                <span className="soft">
                  Entopia's own AI runs right here, for free and without internet. Nobody else sees your files and chats.
                  {size > 0 && ` It downloads ${gigabytes(size)} once and starts now.`}
                </span>
              </button>
              <button onClick={() => go("pick")}>
                <strong>Use a smarter AI online</strong>
                <span className="soft">
                  Pick ChatGPT, Claude, Gemini, Grok, DeepSeek or Kimi. It gets to see the parts of your files and chats it
                  needs.
                </span>
              </button>
            </div>
          </>
        )}
        {step === "pick" && (
          <>
            <h1>Which AI should run it?</h1>
            <p className="soft">
              The one you pick answers, writes your replies and keeps the notes about you. For that it gets parts of your files
              and chats, without asking each time.
            </p>
            <Outside onPicked={() => settle("big", "chats")} onError={fail} />
          </>
        )}
        {step === "plan" && (
          <>
            <h1>Do you pay for Claude or ChatGPT?</h1>
            <p className="soft">Then yours can read your Gmail, Google Calendar and Drive for Entopia.</p>
            <div className="choices">
              {(Object.keys(PLANS) as PlanId[]).map((id) => (
                <button key={id} onClick={() => choose(id)}>
                  <strong>{PLANS[id].name}</strong>
                  <span className="soft">Your mails, meetings and documents go through {PLANS[id].maker}</span>
                </button>
              ))}
              <button onClick={() => choose(null)}>
                <strong>No, neither</strong>
                <span className="soft">Entopia asks Google itself, which is free and has no one in between</span>
              </button>
            </div>
          </>
        )}
        {step === "account" && <Account plan={plan} onOther={() => setPlan(null)} onConnected={setIsConnected} onError={fail} />}
        {step === "chats" && (
          <>
            <h1>Which chats should it know?</h1>
            <Apps inSetup fromStore={status.fromStore} brain={brain} reading={status.reading} onChange={onChange} onError={fail} />
          </>
        )}
        {step === "wait" && (
          <>
            <h1>Throw a stone while you wait</h1>
            <p className="soft">They fill up as the download comes in. Entopia opens by itself when it is here.</p>
            <Practice />
          </>
        )}

        {(hasNext || back) && (
          <div className="row setup-go">
            {hasNext && (
              <button className={isOptional ? undefined : "primary"} onClick={() => go(next)}>
                {step === "hello" ? "Start" : isOptional ? "Skip" : "Next"}
              </button>
            )}
            {back && <button className="quiet" onClick={() => go(back)}>Back</button>}
          </div>
        )}

        {!modelsReady &&
          needs !== null &&
          step !== "trust" &&
          (loading ? (
            <div className="download-row">
              <DownloadBar loading={loading} />
              <button className="quiet" onClick={() => api.pauseDownload()}>
                Pause
              </button>
            </div>
          ) : (
            metered !== null && (
              <div className="setup-load">
                <button onClick={() => start(needs)}>{metered ? "Download now" : "Go on with the download"}</button>
                <p className="small">
                  {metered && "You seem to be on mobile data or a hotspot, so it waits for your OK. "}
                  {gigabytes(status.downloads[needs])} to go, only once.
                </p>
              </div>
            )
          ))}
        {step !== "hello" && <Reading status={status} />}
        {(error ?? problem) && (
          <p className="error" role="alert">
            {error ?? problem}
          </p>
        )}
      </div>

      {step === "hello" && <Example />}
      {step === "wait" && <Stones part={modelsReady ? 1 : part.current} />}
    </main>
  )
}

type AccountProps = {
  plan: PlanId | null
  onOther: () => void
  onConnected: (yes: boolean) => void
  onError: (e: unknown) => void
}

/** Mail, calendar and documents, the way the user picked. */
function Account({ plan, onOther, onConnected, onError }: AccountProps) {
  const { all, load } = useConnections(onError)
  const isDone = all !== null && (all.google.isConnected || all.plan !== null)
  useEffect(() => onConnected(isDone), [isDone, onConnected])
  if (!all) return null
  const act = (work: Promise<unknown>) => work.then(load, onError)
  return (
    <>
      <h1>{isDone ? "It reads them from now on" : plan ? `Read with your ${PLANS[plan].name}` : "Connect Google"}</h1>
      {all.plan ? (
        <UsedPlan all={all} act={act} />
      ) : plan && !all.google.isConnected ? (
        <Plan id={plan} act={act} onOther={onOther} onError={onError} />
      ) : (
        <Google all={all} act={act} onError={onError} />
      )}
    </>
  )
}

/** What it is for, at a glance. */
function Example() {
  return (
    <figure
      className="example"
      aria-label="Someone asks when the lease ends, and the reply has the date from the agreement"
    >
      <p className="lesson-from">Meera</p>
      <p className="lesson-message">
        Hi, quick one. When does the office lease end, and how much notice do we have to give?
      </p>
      <p className="example-reply">
        Hi Meera, it ends on 28 February 2027, and we have to give 60 days' notice in writing.
      </p>
      <figcaption className="small">From Rent_Agreement.pdf, page 3</figcaption>
    </figure>
  )
}

/** Shows that something happens already. */
function Reading({ status: { progress, counts } }: { status: Status }) {
  if (!progress.reading && counts.files === 0) return null
  return (
    <p className="small">
      {progress.reading
        ? `Reading your files, ${progress.done.toLocaleString()} of ${progress.total.toLocaleString()}`
        : `It has read ${counts.files.toLocaleString()} of your files already`}
    </p>
  )
}
