import { useEffect, useRef, useState } from "react"
import * as api from "./api"
import type { PlanId, Status } from "./api"
import { Google, Plan, PLANS, UsedPlan, useConnections } from "./Accounts"
import Apps from "./Apps"
import { fileName } from "./text"
import Logo from "./Logo"
import Name from "./Name"
import { DownloadBar, gigabytes, useDownload } from "./Speed"

type Step = "hello" | "plan" | "account" | "chats" | "folder" | "wait"
type Props = { status: Status; onChange: () => void }

const NEXT: Record<Step, Step> = { hello: "plan", plan: "account", account: "chats", chats: "folder", folder: "wait", wait: "wait" }
const BACK: Partial<Record<Step, Step>> = { plan: "hello", account: "plan", chats: "plan", folder: "chats" }

/** One question after the other, while the AI downloads. Each can be skipped. */
export default function Setup({ status, onChange }: Props) {
  const { loading, error, start } = useDownload(onChange)
  const [problem, setProblem] = useState<string | null>(null)
  const [step, setStep] = useState<Step>(status.isSetUp ? "wait" : "hello")
  const [plan, setPlan] = useState<PlanId | null>(null)
  const [isConnected, setIsConnected] = useState(false)
  const { fail } = useRef({ fail: (e: unknown) => setProblem(String(e)) }).current
  // It starts by itself, unless that could cost money
  const [metered, setMetered] = useState<boolean | null>(null)
  const begun = useRef(false)
  const { modelsReady, mind } = status
  useEffect(() => {
    if (modelsReady || begun.current) return
    begun.current = true
    api.isMetered().then(
      (costs) => {
        setMetered(costs)
        if (!costs) start(mind)
      },
      () => setMetered(true),
    )
  })
  const go = (next: Step) => {
    setProblem(null)
    setStep(next)
    if (next === "wait") api.finishSetup().then(onChange, fail)
  }
  const choose = (next: PlanId | null) => {
    setPlan(next)
    go("account")
  }
  const back = BACK[step]
  // Connecting is the main thing there until it is done
  const isOptional = step === "account" && !isConnected

  return (
    <main className="setup" data-step={step}>
      <div className="setup-steps" key={step}>
        <Logo size={step === "wait" ? 72 : 48} motion={step === "wait" ? "think" : "still"} />
        {step === "hello" && (
          <>
            <h1>It reads your files, then writes your replies</h1>
            <p className="soft">All of it happens on this computer. Your files are not uploaded.</p>
            <Name name={status.name} label="What should it call you?" onChange={onChange} onError={fail} />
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
                  <span className="soft">What it reads goes through {PLANS[id].maker}</span>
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
            <Apps inSetup reading={status.reading} onChange={onChange} onError={fail} />
          </>
        )}
        {step === "folder" && <Folders status={status} pick={() => api.addFolder().then(onChange, fail)} />}
        {step === "wait" && (
          <>
            <h1>The AI is still on its way</h1>
            <p className="soft">Entopia opens by itself when it is here. What you connected is being read meanwhile.</p>
          </>
        )}

        {step !== "wait" && step !== "plan" && (
          <div className="row setup-go">
            <button className={isOptional ? undefined : "primary"} onClick={() => go(NEXT[step])}>
              {step === "folder" ? "Done" : isOptional ? "Skip" : "Next"}
            </button>
            {back && <button className="quiet" onClick={() => go(back)}>Back</button>}
          </div>
        )}
        {step === "plan" && (
          <div className="row setup-go">
            <button className="quiet" onClick={() => go("chats")}>
              Skip
            </button>
            <button className="quiet" onClick={() => go("hello")}>
              Back
            </button>
          </div>
        )}

        {!modelsReady &&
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
                <button onClick={() => start(mind)}>{metered ? "Download the AI" : "Go on with the download"}</button>
                <p className="small">
                  {metered && "You seem to be on mobile data or a hotspot, so it waits for your OK. "}
                  {gigabytes(status.downloads[mind])} to go, only once.
                </p>
              </div>
            )
          ))}
        {(error ?? problem) && (
          <p className="error" role="alert">
            {error ?? problem}
          </p>
        )}
      </div>

      {step === "hello" && <Example />}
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

/** Reading does not need the AI, so it can start while the download runs. */
function Folders({ status, pick }: { status: Status; pick: () => void }) {
  const { folders, progress } = status
  return (
    <>
      <h1>Which folder should it read?</h1>
      <p className="soft">
        {folders.length === 0
          ? "Pick the one with your contracts, invoices, notes and pictures. They stay where they are."
          : `${progress.reading ? `Read ${progress.done} of ${progress.total} files` : "It has read everything"} in ${folders
              .map((folder) => fileName(folder.path))
              .join(", ")}`}
      </p>
      <button onClick={pick}>{folders.length === 0 ? "Pick a folder" : "Add another folder"}</button>
    </>
  )
}
