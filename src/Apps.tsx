import { useCallback, useEffect, useState } from "react"
import * as api from "./api"
import type { AppState, Known, Pick, MindId, Reading } from "./api"
import Accounts, { useConnections } from "./Accounts"
import Browser from "./Browser"
import Calendars from "./Calendars"
import Permissions from "./Permissions"
import Logo from "./Logo"
import { Bar } from "./Sidebar"

type Props = { inSetup?: boolean; fromStore: boolean; brain: MindId | null; reading: Reading; onChange: () => void; onError: (error: unknown) => void }

const some = (count: number, thing: string) => `${count.toLocaleString()} ${thing}${count === 1 ? "" : "s"}`

/** "Read my WhatsApp" and the like, with a switch for each app. */
export default function Apps({ inSetup, fromStore, brain, reading, onChange, onError }: Props) {
  const [apps, setApps] = useState<AppState[]>([])
  const [known, setKnown] = useState<Known[]>([])
  const accounts = useConnections(onError)
  const [picking, setPicking] = useState<{ app: AppState; chats: Pick[] } | null>(null)

  const load = useCallback(
    () =>
      Promise.all([api.apps(), api.knownChats()]).then(([nextApps, nextKnown]) => {
        setApps(nextApps)
        setKnown(nextKnown)
      }, onError),
    [onError],
  )
  useEffect(() => {
    load()
    const timer = window.setInterval(load, 4000)
    return () => window.clearInterval(timer)
  }, [load, reading.state])

  const act = (work: Promise<unknown>) => work.then(load, onError).then(onChange)
  const busy = ["looking", "reading", "paused"].includes(reading.state)

  const [isChoosing, setIsChoosing] = useState(false)
  const read = async (app: AppState, choose = false, inFront = false) => {
    // Only a chat app that goes through its chats by itself has something to pick
    if (app.needs) return act(api.askPermission(app.needs))
    if (!app.opens || app.isMail) return act(api.readApp(app.name, [], [], false))
    setIsChoosing(choose)
    try {
      const chats = await api.appChats(app.name, inFront)
      if (!chats) return
      if (choose) return setPicking({ app, chats })
      const [never, open] = [chats.filter((c) => c.never), chats.filter((c) => !c.never)]
      act(api.readApp(app.name, open.map((c) => c.key), never.map((c) => c.key), false))
    } catch (error) {
      onError(error)
    }
  }

  // Mails from the account make reading the page in the browser needless
  const hasMail = accounts.all?.plan?.has.mail || (accounts.all?.google.isConnected && accounts.all.google.has.mail)
  const shown = apps.filter((app) =>
    inSetup ? !app.isMail && (app.isOpen || app.fromFiles || app.isInstalled || app.read > 0) : !(hasMail && app.name === "Gmail"),
  )

  return (
    <div className={inSetup ? "in-setup" : "panel"}>
      {!inSetup && <h1>Your chats and mail</h1>}
      <p className="soft">
        Press a button and it reads your chats from the app. It leaves unread chats alone, never sends anything, and
        stores what it reads locked on this computer.
      </p>

      <Permissions only={["windows", "disk"]} onError={onError} />
      <Now
        reading={reading}
        app={apps.find((a) => a.name === reading.app)}
        onStop={() => act(api.stopReading())}
        onFront={(app) => (reading.total > 0 ? act(api.readInFront()) : read(app, isChoosing, true))}
        onKeep={(app) => act(api.switchApp(app.name, true))}
      />

      {!inSetup && !picking && accounts.all && (!fromStore || accounts.all.google.isConnected || accounts.all.plan) && <Accounts brain={brain} all={accounts.all} load={accounts.load} onError={onError} />}
      {picking ? (
        <Picker
          app={picking.app}
          chats={picking.chats}
          onCancel={() => setPicking(null)}
          onRead={(chats, never, unreadToo) => {
            setPicking(null)
            act(api.readApp(picking.app.name, chats, never, unreadToo))
          }}
        />
      ) : (
        <ul className="apps">
          {shown.map((app) => (
            <li key={app.name}>
              <div>
                <h2>
                  {app.name}
                  {!app.isTested && <span className="small">not tested yet</span>}
                </h2>
                <p className="soft">{about(app)}</p>
              </div>
              {app.read > 0 && (
                <label className="switch small">
                  <input
                    type="checkbox"
                    role="switch"
                    checked={app.on}
                    onChange={(event) => act(api.switchApp(app.name, event.target.checked))}
                  />
                  Keep up to date
                </label>
              )}
              {app.isOpen || app.fromFiles || app.needs || (app.isInstalled && app.opens && !app.isMail) ? (
                <>
                  {app.opens && !app.isMail && !app.needs && (
                    <button className="quiet" disabled={busy} onClick={() => read(app, true)}>
                      Choose chats
                    </button>
                  )}
                  <button disabled={busy} onClick={() => read(app)}>
                    {app.read > 0 ? "Read again" : `Read my ${app.name}`}
                  </button>
                </>
              ) : (
                <button onClick={() => act(api.openApp(app.name))}>Open {app.name}</button>
              )}
            </li>
          ))}
        </ul>
      )}

      {!picking && !inSetup && <Browser onError={onError} />}
      {!picking && !inSetup && <Calendars onError={onError} />}
      {!picking && !inSetup && known.length > 0 && <Stored known={known} act={act} />}
    </div>
  )
}

function about(app: AppState) {
  const has =
    app.messages > 0 ? `${some(app.messages, "message")} from ${some(app.chats, app.isMail ? "mail" : "chat")}` : ""
  if (has) return has
  if (app.fromFiles) return "Read straight from this computer"
  if (!app.isOpen) return app.isInstalled && app.opens && !app.isMail ? "I open it for you" : "Not open yet"
  return app.opens ? "Open and ready" : "It saves the chats you open and scroll through yourself"
}

/** "Riya, orders and 4 more" */
function listed(names: string[]) {
  const first = names.slice(0, names.length > 4 ? 3 : 4)
  const rest = names.length - first.length
  if (rest > 0) return `${first.join(", ")} and ${rest} more`
  return first.length > 1 ? `${first.slice(0, -1).join(", ")} and ${first[first.length - 1]}` : first[0]
}

type NowProps = {
  reading: Reading
  app?: AppState
  onStop: () => void
  onFront: (app: AppState) => void
  onKeep: (app: AppState) => void
}

/** What it is doing at the moment. */
function Now({ reading, app: known, onStop, onFront, onKeep }: NowProps) {
  const { app, state, done, total, messages, unread, missed, gone, inFront, text } = reading
  if (!state) return null
  if (state === "failed") {
    return (
      <p className="error reading" role="alert">
        {text}
      </p>
    )
  }
  if (state === "done") {
    return (
      <p className="reading" role="status">
        {app} is read. {messages > 0 ? some(messages, "new message") : "Nothing new"}.
        {unread > 0 && ` ${some(unread, "unread chat")} left alone. I read them after you open them.`}
        {missed.length > 0 && ` I found nothing to read in ${listed(missed)}.`}
        {gone > 0 && ` I couldn't find ${some(gone, "chat")} in the list again.`}
        {known && known.read > 0 && !known.on && (
          <button className="more" onClick={() => onKeep(known)}>
            Keep {app} up to date by itself
          </button>
        )}
      </p>
    )
  }
  if (state === "asks") {
    return (
      <section className="reading" role="status">
        <Logo size={30} motion="still" />
        <div>
          <p>
            {total > 0
              ? `${some(total - done, "chat")} in ${app} can't be read behind your other windows`
              : `${app} shows its chats only while it is in front`}
          </p>
          <p className="small">
            {done > 0 && `${some(done, "chat")} done and saved. `}
            With your OK, {app} comes to the front and the mouse moves by itself. Touch the mouse and it stops.
          </p>
        </div>
        <button onClick={onStop}>Not now</button>
        {known && (
          <button className="primary" onClick={() => onFront(known)}>
            {total > 0 ? "Read the rest with my mouse" : "Use my mouse"}
          </button>
        )}
      </section>
    )
  }
  return (
    <section className="reading" role="status">
      <Logo size={30} motion={state === "paused" ? "still" : "think"} />
      <div>
        <p>
          {state === "looking" && `Looking through your chats in ${app}`}
          {state === "reading" &&
            (total > 0 ? `${done} of ${some(total, "chat")} in ${app}` : `${some(done, "mail")} in ${app}`)}
          {state === "paused" && `Paused at ${done} of ${some(total, "chat")}`}
        </p>
        {total > 0 && <Bar value={done / total} />}
        <p className="small ellipsis">
          {state === "paused"
            ? `It goes on by itself once ${app} is out of your way`
            : text || (inFront ? "Leave the mouse alone while it reads" : "You can go on working")}
        </p>
      </div>
      {state !== "looking" && <button onClick={onStop}>Stop</button>}
    </section>
  )
}

type PickerProps = {
  app: AppState
  chats: Pick[]
  onRead: (chats: string[], never: string[], unreadToo: boolean) => void
  onCancel: () => void
}

/** An unread chat is only opened if the user says so, because that marks it as read. */
function Picker({ app, chats, onRead, onCancel }: PickerProps) {
  const [picked, setPicked] = useState(() => new Set(chats.filter((c) => !c.never).map((c) => c.key)))
  const [never, setNever] = useState(() => new Set(chats.filter((c) => c.never).map((c) => c.key)))
  const [unreadToo, setUnreadToo] = useState(false)
  const open = chats.filter((c) => !never.has(c.key))
  const unread = app.fromFiles ? 0 : open.filter((c) => c.unread).length
  const flip = (set: Set<string>, title: string) => {
    const next = new Set(set)
    if (!next.delete(title)) next.add(title)
    return next
  }
  const all = open.length > 0 && open.every((c) => picked.has(c.key))
  const count = open.filter((c) => picked.has(c.key)).length

  return (
    <section className="picker">
      <header>
        <label className="tick">
          <input
            type="checkbox"
            checked={all}
            onChange={() => setPicked(new Set(all ? [] : open.map((c) => c.key)))}
          />
          All {some(open.length, "chat")}
        </label>
        <button onClick={onCancel}>Cancel</button>
        <button
          className="primary"
          disabled={count === 0}
          onClick={() =>
            onRead(
              open.filter((c) => picked.has(c.key)).map((c) => c.key),
              [...never],
              unreadToo,
            )
          }
        >
          Read {some(count, "chat")}
        </button>
      </header>
      {unread > 0 && (
        <label className="tick">
          <input type="checkbox" checked={unreadToo} onChange={(event) => setUnreadToo(event.target.checked)} />
          <span>
            Open the {some(unread, "unread chat")} too <span className="small">They get marked as read</span>
          </span>
        </label>
      )}
      <ul>
        {chats.map((chat) => {
          const left = never.has(chat.key)
          return (
            <li key={chat.key}>
              <label className={left ? "tick soft" : "tick"}>
                <input
                  type="checkbox"
                  disabled={left}
                  checked={!left && picked.has(chat.key)}
                  onChange={() => setPicked(flip(picked, chat.key))}
                />
                <span className="ellipsis">{chat.title}</span>
              </label>
              {chat.unread && !left && !app.fromFiles && (
                <span className="small">{unreadToo ? "Unread" : "Unread, so I read it after you open it"}</span>
              )}
              <button className="quiet" onClick={() => setNever(flip(never, chat.key))}>
                {left ? "Allow" : "Never read"}
              </button>
            </li>
          )
        })}
      </ul>
      <p className="small">
        {app.fromFiles
          ? `It reads them straight from this computer, so nothing gets marked as read.`
          : app.staysBehind
            ? `${app.name} stays behind your other windows, so you can go on working. It never comes to the front unless you press a button for that.`
            : `${app.name} can only be read in front. I ask you before it comes there and the mouse moves.`}
      </p>
    </section>
  )
}

type StoredProps = { known: Known[]; act: (work: Promise<unknown>) => void }

/** Everything that is stored, so it can be forgotten again. */
function Stored({ known, act }: StoredProps) {
  const [open, setOpen] = useState(false)
  const [sure, setSure] = useState("")
  const [find, setFind] = useState("")
  const apps = [...new Set(known.map((k) => k.app))]
  const shown = known.filter((k) => k.title.toLowerCase().includes(find.trim().toLowerCase()))

  if (!open) {
    return (
      <button className="more" onClick={() => setOpen(true)}>
        See or forget what is stored
      </button>
    )
  }
  return (
    <section className="stored">
      <h2>Stored on this computer</h2>
      <div className="row">
        {apps.map((app) => (
          <button
            key={app}
            onClick={() => {
              if (sure !== app) return setSure(app)
              setSure("")
              act(api.forgetApp(app))
            }}
          >
            {sure === app ? `Click again to forget ${app}` : `Forget ${app}`}
          </button>
        ))}
      </div>
      <input
        value={find}
        placeholder="Find a chat"
        aria-label="Find a chat"
        onChange={(e) => setFind(e.target.value)}
      />
      <ul>
        {shown.slice(0, 200).map((chat) => (
          <li key={chat.id}>
            <p className="ellipsis">
              {chat.title}{" "}
              <span className="small">{`${chat.app}, ${chat.never ? "never read" : some(chat.messages, "message")}`}</span>
            </p>
            {chat.never ? (
              <button className="quiet" onClick={() => act(api.allowChat(chat.id))}>
                Allow again
              </button>
            ) : (
              <>
                <button className="quiet" onClick={() => act(api.forgetChat(chat.id, false))}>
                  Forget
                </button>
                <button className="quiet" onClick={() => act(api.forgetChat(chat.id, true))}>
                  Forget and never read
                </button>
              </>
            )}
          </li>
        ))}
      </ul>
    </section>
  )
}
