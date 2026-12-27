import { useEffect, useState } from "react"
import * as api from "./api"
import type { Hit } from "./api"

const HAS_PICTURE = /\.(pdf|png|jpe?g|webp|bmp|tiff?)$/i

type Props = { hit: Hit; onClose: () => void; onError: (error: unknown) => void }

export default function Preview({ hit, onClose, onError }: Props) {
  const file = !api.isChat(hit.path)
  const isOnline = api.isOnline(hit.path)
  const visual = file && !isOnline && HAS_PICTURE.test(hit.name)
  const [picture, setPicture] = useState<string | null>(null)
  const [problem, setProblem] = useState<string | null>(null)

  useEffect(() => {
    setPicture(null)
    setProblem(null)
    if (!visual) return
    let alive = true
    let url: string | undefined
    api.pagePicture(hit.path, hit.page).then(
      (made) => {
        url = made
        if (alive) setPicture(made)
        else URL.revokeObjectURL(made)
      },
      (error) => alive && setProblem(String(error)),
    )
    return () => {
      alive = false
      if (url) URL.revokeObjectURL(url)
    }
  }, [hit.path, hit.page, visual])

  return (
    <section className="preview" aria-label="Preview">
      <header>
        <div>
          <p className="preview-name" title={file && !isOnline ? hit.path : undefined}>
            {hit.name}
          </p>
          <p className="small">
            {[hit.label, file && new Date(hit.modified).toLocaleDateString(undefined, { dateStyle: "medium" })]
              .filter(Boolean)
              .join(", ")}
          </p>
        </div>
        {file && !isOnline && <button onClick={() => api.showInFolder(hit.path).catch(onError)}>Show in folder</button>}
        {file && <button onClick={() => api.openFile(hit.path).catch(onError)}>{isOnline ? "Open in Drive" : "Open"}</button>}
        <button onClick={onClose}>Close</button>
      </header>
      <div className="page" key={hit.chunkId}>
        {picture && <img src={picture} alt={`${hit.name} ${hit.label}`} />}
        {visual && !picture && !problem && <p className="waiting">Opening the page</p>}
        {(!visual || problem) && <pre>{hit.text}</pre>}
        {problem && <p className="error small">{problem}</p>}
      </div>
    </section>
  )
}
