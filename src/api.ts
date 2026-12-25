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
export type Waiting = { title: string; network: string; lines: string[]; time: number }

export type Status = {
  modelsReady: boolean
  mind: Mind
  /** Bytes still to download for each model */
  downloads: Record<Mind, number>
  searchReady: boolean
  engineFailed: boolean
  /** What the user wants to be called, or empty */
  name: string
  /** If Magic Reply is on, or null where it does not exist yet */
  magic: boolean | null
  atLogin: boolean
  folders: Folder[]
  counts: { files: number; problems: number; chunks: number; embedded: number }
  progress: { reading: string | null; done: number; total: number; onlineOnly: number; blocked: number; error: string | null }
  beeper: {
    connected: boolean
    syncing: boolean
    networks: string[]
    chats: number
    messages: number
    error: string | null
  }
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
export const learn = (start: boolean) => invoke<void>("learn", { start })

export const connectBeeper = (token: string) => invoke<void>("connect_beeper", { token })
export const disconnectBeeper = () => invoke<void>("disconnect_beeper")
export const getBeeper = () => invoke<void>("get_beeper")

export function ask(chat: number | null, message: string, onAnswer: (answer: Answer) => void) {
  const channel = new Channel<Answer>()
  channel.onmessage = onAnswer
  const today = new Date().toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long", year: "numeric" })
  return invoke<void>("ask", { chat, message, today, channel })
}

export const waiting = () => invoke<Waiting[]>("waiting")

export function useMind(mind: Mind, onProgress: (done: number, total: number) => void) {
  const channel = new Channel<{ done: number; total: number }>()
  channel.onmessage = ({ done, total }) => onProgress(done, total)
  return invoke<void>("use_mind", { mind, channel })
}

export async function pagePicture(path: string, page: number | null, small = false) {
  const bytes = await invoke<ArrayBuffer>("page_picture", { path, page, small })
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }))
}
