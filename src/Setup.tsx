import { useState } from "react"
import * as api from "./api"
import type { Status } from "./api"
import { fileName } from "./text"
import Name from "./Name"
import { DownloadBar, gigabytes, useDownload } from "./Speed"

type Props = { status: Status; onChange: () => void; onSkip: () => void }

export default function Setup({ status, onChange, onSkip }: Props) {
  const { loading, error, start } = useDownload(onChange)
  const [problem, setProblem] = useState<string | null>(null)
  const fail = (e: unknown) => setProblem(String(e))
  const pick = () => api.addFolder().then(onChange, fail)

  return (
    <main className="setup">
      <div className="setup-steps">
        <h1>It reads your files, then writes your replies</h1>
        <p className="soft">All of it happens on this computer. Your files are not uploaded.</p>

        <Name name={status.name} label="What should it call you?" onChange={onChange} onError={fail} />

        {!status.modelsReady ? (
          loading ? (
            <>
              <DownloadBar loading={loading} />
              <Folders status={status} pick={pick} />
            </>
          ) : (
            <>
              <button className="primary" onClick={() => start(status.mind)}>
                Download the AI
              </button>
              <p className="small">
                {gigabytes(status.downloads[status.mind])}, only once. After that it works without internet.
              </p>
            </>
          )
        ) : (
          <>
            <h2>What should it read first?</h2>
            <div className="choices">
              <button onClick={pick}>
                <strong>A folder</strong>
                <span className="soft">Contracts, invoices, notes and pictures</span>
              </button>
              <button onClick={onSkip}>
                <strong>My chats and mail</strong>
                <span className="soft">WhatsApp, Gmail, Outlook, Slack and more</span>
              </button>
            </div>
            <p className="small">You can add the other one any time.</p>
          </>
        )}
        {(error ?? problem) && (
          <p className="error" role="alert">
            {error ?? problem}
          </p>
        )}
      </div>

      <Example />
    </main>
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
  if (folders.length === 0) {
    return (
      <>
        <button onClick={pick}>Pick a folder to read</button>
        <p className="small">It starts reading while this downloads.</p>
      </>
    )
  }
  return (
    <>
      <p className="soft">
        {progress.reading ? `Read ${progress.done} of ${progress.total} files` : `${status.counts.files} files read`}
        {" in "}
        {folders.map((folder) => fileName(folder.path)).join(", ")}
      </p>
      <button className="quiet" onClick={pick}>
        Add another folder
      </button>
    </>
  )
}
