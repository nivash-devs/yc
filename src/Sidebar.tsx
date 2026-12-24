import { useState } from "react"
import * as api from "./api"
import type { Chat, Problem, Status } from "./api"
import { fileName } from "./text"

type Props = {
  status: Status
  chats: Chat[]
  chat: number | null
  memory: boolean
  onChat: (chat: number | null) => void
  onDelete: (chat: number) => void
  onMemory: () => void
  onChange: () => void
  onError: (error: unknown) => void
}

export default function Sidebar(props: Props) {
  const { status, chats, chat, memory, onChat, onDelete, onMemory, onChange, onError } = props
  const [problems, setProblems] = useState<Problem[] | null>(null)
  const { counts, progress } = status
  const act = (work: Promise<unknown>) => work.then(onChange, onError)

  return (
    <aside className="sidebar">
      <button className="primary" onClick={() => onChat(null)}>
        New chat
      </button>

      <ul className="chats">
        {chats.map((c) => (
          <li key={c.id} className={c.id === chat ? "current" : undefined}>
            <button
              className="chat-title"
              title={c.title}
              aria-current={c.id === chat || undefined}
              onClick={() => onChat(c.id)}
            >
              {c.title}
            </button>
            <button className="quiet remove" aria-label={`Delete chat ${c.title}`} onClick={() => onDelete(c.id)}>
              Delete
            </button>
          </li>
        ))}
      </ul>

      <button className={memory ? "nav current" : "nav"} aria-current={memory || undefined} onClick={onMemory}>
        What it knows about you
      </button>

      <h2>Folders</h2>
      <ul className="folders">
        {status.folders.map((folder) => (
          <li key={folder.path} title={folder.path}>
            <span className="folder-name">{fileName(folder.path)}</span>
            <span className="folder-count">{folder.missing ? "not found" : folder.files.toLocaleString()}</span>
            <button
              className="quiet remove"
              aria-label={`Stop searching ${fileName(folder.path)}`}
              title="Stop searching this folder. Your files are not touched"
              onClick={() => act(api.removeFolder(folder.path))}
            >
              Remove
            </button>
          </li>
        ))}
      </ul>
      <button onClick={() => act(api.addFolder())}>Add folder</button>

      <Progress status={status} />
      {progress.error && <p className="error small">{progress.error}</p>}
      {status.engineFailed && !progress.error && <p className="error small">The AI could not start</p>}
      {progress.onlineOnly > 0 && (
        <p className="small">
          {progress.onlineOnly.toLocaleString()} cloud files are not on this computer, so they are skipped
        </p>
      )}
      {progress.blocked > 0 && (
        <p className="small">{progress.blocked.toLocaleString()} places could not be opened</p>
      )}
      <div className="row">
        <button className="quiet" onClick={() => act(api.rescan())}>
          Check for changes
        </button>
        {counts.problems > 0 && (
          <button className="quiet" onClick={() => api.problems().then(setProblems, onError)}>
            {counts.problems.toLocaleString()} unreadable
          </button>
        )}
      </div>

      {problems && (
        <dialog
          className="dialog"
          aria-label="Files that could not be read"
          ref={(dialog) => {
            if (dialog && !dialog.open) dialog.showModal()
          }}
          onClose={() => setProblems(null)}
          onClick={(event) => event.target === event.currentTarget && event.currentTarget.close()}
        >
          <header>
            <h2>Files that could not be read</h2>
            <button onClick={() => setProblems(null)}>Close</button>
          </header>
          <ul>
            {problems.map((problem) => (
              <li key={problem.path} title={problem.path}>
                <span>{problem.name}</span>
                <span className="small">{problem.error}</span>
              </li>
            ))}
          </ul>
        </dialog>
      )}
    </aside>
  )
}

function Progress({ status }: { status: Status }) {
  const { counts, progress } = status
  const waiting = counts.chunks - counts.embedded
  if (progress.reading) {
    return (
      <div className="progress">
        <p>
          Reading {progress.done + 1} of {progress.total}
        </p>
        <Bar value={progress.done / progress.total} />
        <p className="small ellipsis">{progress.reading}</p>
      </div>
    )
  }
  if (waiting > 0) {
    return (
      <div className="progress">
        <p>Learning what they mean</p>
        <Bar value={counts.embedded / counts.chunks} />
        <p className="small">You can already search</p>
      </div>
    )
  }
  return (
    <p className="progress">
      {counts.files === 0 ? "No files read yet" : `${counts.files.toLocaleString()} files ready`}
    </p>
  )
}

export function Bar({ value }: { value: number }) {
  const percent = Math.round(Math.min(Math.max(value || 0, 0), 1) * 100)
  return (
    <div className="bar" role="progressbar" aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
      <div style={{ width: `${percent}%` }} />
    </div>
  )
}
