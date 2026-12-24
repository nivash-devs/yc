import { useState } from "react"
import * as api from "./api"
import type { Status } from "./api"
import { fileName } from "./text"
import { DownloadBar, gigabytes, useDownload } from "./Speed"

type Props = { status: Status; onChange: () => void; onSkip: () => void }

export default function Setup({ status, onChange, onSkip }: Props) {
  const { loading, error, start } = useDownload(onChange)
  const [problem, setProblem] = useState<string | null>(null)
  const pick = () => api.addFolder().then(onChange, (e) => setProblem(String(e)))

  return (
    <main className="setup">
      <div>
        <h1>An assistant that knows your stuff</h1>
        <p>It reads your files on this computer, answers questions about them and drafts what you need to write. Your files are not uploaded.</p>

        {!status.modelsReady ? (
          <>
            {loading ? (
              <DownloadBar loading={loading} />
            ) : (
              <button className="primary" onClick={() => start(status.mind)}>
                Download the AI
              </button>
            )}
            <p className="small">
              {!loading && `One download of ${gigabytes(status.downloads[status.mind])}. `}
              After that it works without internet.
            </p>
            {loading && <Folders status={status} pick={pick} />}
          </>
        ) : (
          <>
            <button className="primary" onClick={pick}>
              Pick a folder
            </button>
            <button className="quiet" onClick={onSkip}>
              Start with my chats instead
            </button>
          </>
        )}
        {(error ?? problem) && (
          <p className="error" role="alert">
            {error ?? problem}
          </p>
        )}
      </div>
    </main>
  )
}

/** Reading does not need the AI, so it can start while the download runs. */
function Folders({ status, pick }: { status: Status; pick: () => void }) {
  const { folders, progress } = status
  if (folders.length === 0) {
    return (
      <>
        <button onClick={pick}>Pick a folder</button>
        <p className="small">It starts reading while this downloads.</p>
      </>
    )
  }
  return (
    <>
      <p className="soft">
        {progress.reading ? `Reading ${progress.done + 1} of ${progress.total} files` : `${status.counts.files} files read`}
        {" in "}
        {folders.map((folder) => fileName(folder.path)).join(", ")}
      </p>
      <button className="quiet" onClick={pick}>
        Add another folder
      </button>
    </>
  )
}
