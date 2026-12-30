import { useState, type ReactNode } from "react"
import * as api from "./api"
import type { Chat, Problem, Status } from "./api"
import Logo, { Brand } from "./Logo"
import { usePace } from "./Speed"
import { fileName } from "./text"
import Update from "./Update"

export type View = "chat" | "magic" | "memory" | "apps" | "speed"

type Props = {
  status: Status
  chats: Chat[]
  chat: number | null
  view: View
  onChat: (chat: number | null) => void
  onDelete: (chat: number) => void
  onView: (view: View) => void
  onChange: () => void
  onError: (error: unknown) => void
}

export default function Sidebar(props: Props) {
  const { status, chats, chat, view, onChat, onDelete, onView, onChange, onError } = props
  const [problems, setProblems] = useState<Problem[] | null>(null)
  const { counts, progress } = status
  const act = (work: Promise<unknown>) => work.then(onChange, onError)

  return (
    <aside className="sidebar">
      <Brand />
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

      <nav>
        {status.magic !== null && (
          <Tab view="magic" current={view} onView={onView}>
            Shortcuts
          </Tab>
        )}
        <Tab view="memory" current={view} onView={onView}>
          What it knows about you
        </Tab>
        <Tab view="apps" current={view} onView={onView}>
          {status.people > 0 ? "Chats and calendar" : "Read my chats"}
        </Tab>
        <Tab view="speed" current={view} onView={onView}>
          AI and settings
        </Tab>
      </nav>

      <Files status={status} act={act} />
      {status.update && <Update version={status.update} onError={onError} />}
      {status.usage === "ask" && (
        <section className="update asks-usage">
          <p>Can Entopia count how often it is used?</p>
          <p className="small">Never your name, files, chats or questions.</p>
          <div className="row">
            <button onClick={() => act(api.setUsage(true))}>Yes</button>
            <button className="quiet" onClick={() => act(api.setUsage(false))}>
              No
            </button>
          </div>
        </section>
      )}

      <Progress status={status} act={act} />
      {progress.error && <p className="error small">{progress.error}</p>}
      {status.engineFailed && !progress.error && <p className="error small">The AI could not start</p>}
      {progress.onlineOnly > 0 && (
        <p className="small">
          {progress.onlineOnly.toLocaleString()} cloud files are not on this computer, so they are skipped
        </p>
      )}
      {progress.blocked > 0 && <p className="small">{progress.blocked.toLocaleString()} places could not be opened</p>}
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

/** What it reads. Usually everything, so the folders are only there for those who look for them. */
function Files({ status, act }: { status: Status; act: (work: Promise<unknown>) => void }) {
  const { folders, everything, leftOut } = status
  const list = (
    <ul className="folders">
      {folders.map((folder) => (
        <li key={folder.path} title={folder.path}>
          <span className="folder-name">{fileName(folder.path)}</span>
          <span className="folder-count">{folder.missing ? "not found" : folder.files.toLocaleString()}</span>
          <button
            className="quiet remove"
            aria-label={`Stop reading ${fileName(folder.path)}`}
            title="Stop reading this folder. Your files are not touched"
            onClick={() => act(api.removeFolder(folder.path))}
          >
            {everything ? "Leave out" : "Remove"}
          </button>
        </li>
      ))}
      {leftOut.map((path) => (
        <li key={path} title={path} className="left-out">
          <span className="folder-name">{fileName(path)}</span>
          <span className="folder-count">left out</span>
          <button className="quiet remove" aria-label={`Read ${fileName(path)} again`} onClick={() => act(api.takeBack(path))}>
            Read
          </button>
        </li>
      ))}
    </ul>
  )
  if (!everything) {
    return (
      <>
        <h2>Folders</h2>
        {folders.length > 0 && list}
        <button onClick={() => act(api.readEverything())}>Read all my files</button>
      </>
    )
  }
  return (
    <details className="files">
      <summary>All your files</summary>
      {list}
      <div className="row">
        <button className="quiet" onClick={() => act(api.leaveOut())}>
          Leave one out
        </button>
        <button className="quiet" onClick={() => act(api.addFolder())}>
          Add another
        </button>
      </div>
    </details>
  )
}

type TabProps = { view: View; current: View; onView: (view: View) => void; children: ReactNode }

function Tab({ view, current, onView, children }: TabProps) {
  const here = view === current
  return (
    <button className={here ? "nav current" : "nav"} aria-current={here || undefined} onClick={() => onView(view)}>
      {children}
    </button>
  )
}

function Progress({ status, act }: { status: Status; act: (work: Promise<unknown>) => void }) {
  const { counts, progress } = status
  const waiting = counts.chunks - counts.embedded
  const left = usePace(progress.reading ? progress.done : counts.embedded, progress.reading ? progress.total : counts.chunks)
  if (progress.reading) {
    return (
      <div className="progress">
        <p className="with-logo">
          <Logo size={18} motion="think" />
          Read {progress.done.toLocaleString()} of {progress.total.toLocaleString()}
        </p>
        <Bar value={progress.done / progress.total} />
        {left && <p className="small">{left} left</p>}
        <p className="small ellipsis">{progress.reading}</p>
      </div>
    )
  }
  if (waiting > 0) {
    return (
      <div className="progress">
        <p className="with-logo">
          <Logo size={18} motion="think" />
          Learning what they mean
        </p>
        <Bar value={counts.embedded / counts.chunks} />
        <p className="small">
          {counts.embedded.toLocaleString()} of {counts.chunks.toLocaleString()} parts{left && `, ${left} left`}
        </p>
        <p className="small">
          {status.hurries ? "It uses the whole computer now, so other apps can get slow." : "You can already search. It goes slower while you work."}
        </p>
        <button className="quiet" onClick={() => act(api.hurry(!status.hurries))}>
          {status.hurries ? "Back to the background" : "Finish sooner"}
        </button>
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
