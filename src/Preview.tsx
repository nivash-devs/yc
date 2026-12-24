import { useEffect, useState } from "react"
import * as api from "./api"
import type { Hit } from "./api"

const HAS_PICTURE = /\.(pdf|png|jpe?g|webp|bmp|tiff?)$/i

export default function Preview({ hit, onError }: { hit: Hit; onError: (error: unknown) => void }) {
  const visual = HAS_PICTURE.test(hit.name)
  const [picture, setPicture] = useState<string | null>(null)
  const [problem, setProblem] = useState<string | null>(null)

  useEffect(() => {
    setPicture(null)
    setProblem(null)
    if (!visual) return
    let alive = true
    let url: string | undefined
    api.pagePicture(hit.fileId, hit.page).then(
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
  }, [hit.fileId, hit.page, visual])

  return (
    <section className="preview" aria-label="Preview">
      <header>
        <div>
          <p className="preview-name" title={hit.path}>
            {hit.name}
          </p>
          <p className="small">
            {[hit.label, new Date(hit.modified).toLocaleDateString(undefined, { dateStyle: "medium" })]
              .filter(Boolean)
              .join(", ")}
          </p>
        </div>
        <button onClick={() => api.showInFolder(hit.fileId).catch(onError)}>Show in folder</button>
        <button onClick={() => api.openFile(hit.fileId).catch(onError)}>Open</button>
      </header>
      <div className="page" key={hit.chunkId}>
        {picture && <img src={picture} alt={`${hit.name} ${hit.label}`} />}
        {(!visual || problem) && <pre>{hit.text}</pre>}
        {problem && <p className="error small">{problem}</p>}
      </div>
    </section>
  )
}
