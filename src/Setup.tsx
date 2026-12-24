import { useState } from "react"
import * as api from "./api"
import type { Status } from "./api"
import { Bar } from "./Sidebar"

const gigabytes = (bytes: number) => (bytes / 1e9).toFixed(1)

export default function Setup({ status, onChange }: { status: Status; onChange: () => void }) {
  const [download, setDownload] = useState<{ done: number; total: number } | null>(null)
  const [error, setError] = useState<string | null>(null)

  const start = async () => {
    setError(null)
    setDownload({ done: 0, total: 0 })
    try {
      await api.downloadModels((done, total) => setDownload({ done, total }))
      onChange()
    } catch (problem) {
      setError(String(problem))
    }
    setDownload(null)
  }

  return (
    <main className="setup">
      <div>
        <h1>An assistant that knows your stuff</h1>
        <p>It reads your files on this computer, answers questions about them and drafts what you need to write. Nothing is uploaded.</p>

        {!status.modelsReady ? (
          <>
            {download ? (
              <div className="download">
                <Bar value={download.total ? download.done / download.total : 0} />
                <p className="small">
                  {download.total
                    ? `${gigabytes(download.done)} of ${gigabytes(download.total)} GB`
                    : "Starting the download"}
                </p>
              </div>
            ) : (
              <button className="primary" onClick={start}>
                Download the AI
              </button>
            )}
            <p className="small">One download of about 5 GB. After that it works without internet.</p>
          </>
        ) : (
          <button className="primary" onClick={() => api.addFolder().then(onChange, (e) => setError(String(e)))}>
            Pick a folder
          </button>
        )}
        {error && <p className="error">{error}</p>}
      </div>
    </main>
  )
}
