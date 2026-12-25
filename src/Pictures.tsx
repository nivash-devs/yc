import { useEffect, useState } from "react"
import * as api from "./api"
import type { Hit } from "./api"

/** More at once would keep a small laptop busy, the rest is one click away. */
const FIRST = 12

type Props = { hits: Hit[]; named: boolean; open: Hit | null; onOpen: (hit: Hit) => void; onGrow: () => void }

/** The pictures of an answer, in their real shape. */
export default function Pictures({ hits, named, open, onOpen, onGrow }: Props) {
  const [all, setAll] = useState(false)
  const visible = all ? hits : hits.slice(0, FIRST)
  return (
    <>
      <div className={hits.length === 1 ? "pictures one" : "pictures"}>
        {visible.map((hit) => (
          <Picture
            key={`${hit.path} ${hit.page}`}
            hit={hit}
            named={named}
            open={open?.path === hit.path && open.page === hit.page}
            onOpen={() => onOpen(hit)}
            onGrow={onGrow}
          />
        ))}
      </div>
      {visible.length < hits.length && (
        <button className="more" onClick={() => setAll(true)}>
          Show all {hits.length}
        </button>
      )}
    </>
  )
}

type OneProps = { hit: Hit; named: boolean; open: boolean; onOpen: () => void; onGrow: () => void }

function Picture({ hit, named, open, onOpen, onGrow }: OneProps) {
  const [url, setUrl] = useState<string | null>(null)
  const [problem, setProblem] = useState<string | null>(null)

  useEffect(() => {
    let alive = true
    let made: string | undefined
    api.pagePicture(hit.path, hit.page, true).then(
      (picture) => {
        made = picture
        if (alive) setUrl(picture)
        else URL.revokeObjectURL(picture)
      },
      (error) => alive && setProblem(String(error)),
    )
    return () => {
      alive = false
      if (made) URL.revokeObjectURL(made)
    }
  }, [hit.path, hit.page])

  if (problem) {
    return (
      <p className="small">
        {hit.name}. {problem}
      </p>
    )
  }
  return (
    <button className={open ? "picture open" : "picture"} onClick={onOpen} title={hit.path} aria-label={`Open ${hit.name}`}>
      {url ? <img src={url} alt="" onLoad={onGrow} /> : <span className="picture-wait" />}
      {named && <span className="small ellipsis">{hit.name}</span>}
    </button>
  )
}
