import { Channel, invoke } from "@tauri-apps/api/core"

export type Hit = {
  chunkId: number
  fileId: number
  name: string
  path: string
  page: number | null
  label: string
  text: string
  modified: number
  /** A picture the user asked to see. Missing in older chats. */
  shown?: boolean
  /** A draft took a fact from here */
  used?: boolean
}

export type Folder = { path: string; files: number; missing: boolean }
export type Problem = { name: string; path: string; error: string }
export type Chat = { id: number; title: string }
export type Turn = { question: string; answer: string; sources: Hit[] }
/** What the user said to remember, how they write, and the notes made from their files. */
export type MemoryPart = "told" | "style" | "about"

/** The model that writes. */
export type Mind = "fast" | "smart"
/** Someone who wrote last, with what the user could answer. */
export type Waiting = {
  id: string
  name: string
  /** Only for a mail */
  subject: string | null
  app: string
  lines: string[]
  time: number
  /** Empty until it is written */
  reply: string
  /** Only the user knows the answer, a yes or no or a few words */
  asks: "yes" | "words" | null
  sources: string[]
  /** If the user is free then */
  hint: string | null
}
/** Times are in milliseconds. */
export type Meeting = { start: number; end: number; all_day: boolean; title: string; place: string }
export type Calendar = { name: string; place: string; error: string }

export type Reading = {
  app: string
  /** Empty if nothing goes on */
  state: "" | "looking" | "reading" | "paused" | "done" | "failed"
  done: number
  total: number
  messages: number
  /** The chat it is in, or what went wrong */
  text: string
}

/** A chat or mail app with its switch. */
export type AppState = {
  name: string
  /** Goes through the chats by itself. The others are read while the user looks at them. */
  opens: boolean
  isMail: boolean
  isOpen: boolean
  fromFiles: boolean
  on: boolean
  read: number
  chats: number
  messages: number
  site: string | null
  /** What a Mac has to be told first */
  needs: "disk" | "windows" | null
}

export type Permission = { id: string; name: string; about: string; given: boolean }

export type Pick = { title: string; unread: boolean; quiet: boolean; never: boolean }
export type Known = { id: string; title: string; app: string; messages: number; newest: number; never: boolean }

export type Status = {
  modelsReady: boolean
  mind: Mind
  /** Bytes still to download for each model */
  downloads: Record<Mind, number>
  searchReady: boolean
  engineFailed: boolean
  /** What the user wants to be called, or empty */
  name: string
  /** If Magic Reply is on */
  magic: boolean
  atLogin: boolean
  version: string
  /** The newer version that is ready to install */
  update: string | null
  /** If it looks for new versions by itself */
  updates: boolean
  folders: Folder[]
  counts: { files: number; problems: number; chunks: number; embedded: number }
  progress: { reading: string | null; done: number; total: number; onlineOnly: number; blocked: number; error: string | null }
  /** What is being read from an app right now */
  reading: Reading
  /** How many chats are known */
  people: number
  learning: { running: boolean; current: string | null; done: number; left: number; error: string | null }
}

export type Answer =
  | { type: "started"; chat: number }
  | { type: "sources"; sources: Hit[] }
  | { type: "loading" }
  | { type: "text"; text: string }
  | { type: "done" }
  | { type: "error"; message: string }

export const status = () => invoke<Status>("status")
export const addFolder = () => invoke<boolean>("add_folder")
export const removeFolder = (path: string) => invoke<void>("remove_folder", { path })
export const rescan = () => invoke<void>("rescan")
export const problems = () => invoke<Problem[]>("problems")
export const openFile = (path: string) => invoke<void>("open_file", { path })
export const showInFolder = (path: string) => invoke<void>("show_in_folder", { path })
export const stopAnswer = () => invoke<void>("stop_answer")
export const chats = () => invoke<Chat[]>("chats")
export const turns = (chat: number) => invoke<Turn[]>("turns", { chat })
export const deleteChat = (chat: number) => invoke<void>("delete_chat", { chat })
export const memory = (part: MemoryPart) => invoke<string>("memory", { part })
export const saveMemory = (part: MemoryPart, text: string) => invoke<void>("save_memory", { part, text })
export const saveName = (name: string) => invoke<void>("save_name", { name })
export const setMagic = (on: boolean) => invoke<void>("set_magic", { on })
export const setAtLogin = (on: boolean) => invoke<void>("set_at_login", { on })
export const permissions = () => invoke<Permission[]>("permissions")
export const askPermission = (id: string) => invoke<void>("ask_permission", { id })
export const learn = (start: boolean) => invoke<void>("learn", { start })

export const apps = () => invoke<AppState[]>("apps")
export const appChats = (app: string) => invoke<Pick[]>("app_chats", { app })
export const readApp = (app: string, chats: string[], never: string[]) => invoke<void>("read_app", { app, chats, never })
/** Opens the app, or its website if it is not installed. */
export const openApp = (name: string) => invoke<void>("magic_open", { name })
export const stopReading = () => invoke<void>("stop_reading")
export const switchApp = (app: string, on: boolean) => invoke<void>("switch_app", { app, on })
export const knownChats = () => invoke<Known[]>("known_chats")
export const forgetChat = (id: string, never: boolean) => invoke<void>("forget_chat", { id, never })
export const allowChat = (id: string) => invoke<void>("allow_chat", { id })
export const forgetApp = (app: string) => invoke<void>("forget_app", { app })
export const forgetEverything = () => invoke<void>("forget_everything")

/** Chats are not files, so there is nothing to open. */
export const isChat = (path: string) => path.startsWith("chat:")

export function ask(chat: number | null, message: string, onAnswer: (answer: Answer) => void) {
  const channel = new Channel<Answer>()
  channel.onmessage = onAnswer
  const today = new Date().toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long", year: "numeric" })
  return invoke<void>("ask", { chat, message, today, channel })
}

export const waiting = () => invoke<Waiting[]>("waiting")
export const writeReply = (id: string, notes: string) => invoke<void>("write_reply", { id, notes })
export const changeReply = (id: string, text: string) => invoke<void>("change_reply", { id, text })
export const skipReply = (id: string) => invoke<void>("skip_reply", { id })
/** Puts it into the box of its app and says how that went. */
export const putReply = (id: string, text: string) => invoke<string>("put_reply", { id, text })
export const today = () => invoke<Meeting[]>("today")
export const calendars = () => invoke<Calendar[]>("calendars")
export const addCalendar = (place: string) => invoke<void>("add_calendar", { place })
export const forgetCalendar = (place: string) => invoke<void>("forget_calendar", { place })

export function useMind(mind: Mind, onProgress: (done: number, total: number) => void) {
  const channel = new Channel<{ done: number; total: number }>()
  channel.onmessage = ({ done, total }) => onProgress(done, total)
  return invoke<void>("use_mind", { mind, channel })
}

/** The app closes and opens again when it is done. */
export function installUpdate(onProgress: (done: number, total: number) => void) {
  const channel = new Channel<{ done: number; total: number }>()
  channel.onmessage = ({ done, total }) => onProgress(done, total)
  return invoke<void>("install_update", { channel })
}
export const setUpdates = (on: boolean) => invoke<void>("set_updates", { on })

export async function pagePicture(path: string, page: number | null, small = false) {
  const bytes = await invoke<ArrayBuffer>("page_picture", { path, page, small })
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }))
}
