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
export type Turn = { question: string; answer: string; sources: Hit[]; shown?: Shown; /** The bigger AI that wrote it */ writer?: MindId | "" }

/** One message of a chat. */
export type Line = {
  /** "You" for the user, "Someone" if the app did not show who it was */
  who: string
  text: string
  /** The message it answers, or empty */
  reply: string
  time: number
  pictures: string[]
}
/** A chat or a mail with an answer. */
export type Card = {
  id: string
  title: string
  network: string
  direct: boolean
  time: number
  waiting: boolean
  text: string
  is_written: boolean
  lines: Line[]
  face: string | null
}
/** `news` is one line for each chat, `messages` the messages themselves. Empty for mails. */
export type Shown = { view: "news" | "messages" | ""; cards: Card[] }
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
  lines: { who: string; text: string; time: number }[]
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

/** What to read from Google. */
export type Wanted = { mail: boolean; calendar: boolean; files: boolean }
export type PlanId = "claude" | "chatgpt"
export type Doing = {
  state: "" | "signing-in" | "reading"
  what: "" | keyof Wanted
  done: number
  /** Zero if it is not known */
  total: number
  error: string
}
type Source = { has: Wanted; isRead: boolean; doing: Doing; mails: number; files: number }
/** The accounts that mails, meetings and documents come from. */
export type Connections = {
  /** `isReady` if this version can ask Google at all */
  google: Source & { isReady: boolean; isConnected: boolean; email: string }
  plan: (Source & { id: PlanId }) | null
}
export type FoundPlan = {
  id: PlanId
  isInstalled: boolean
  isSignedIn: boolean
  isPaid: boolean
  /** What is connected there, or null if that can't be told */
  has: Wanted | null
  isTested: boolean
}

export type Reading = {
  app: string
  /** Empty if nothing goes on */
  state: "" | "looking" | "reading" | "paused" | "asks" | "done" | "failed"
  done: number
  total: number
  messages: number
  /** Left alone, because opening them would mark them as read */
  unread: number
  /** Opened without anything to read */
  missed: string[]
  /** Not in the list any more */
  gone: number
  /** The app is in front and the mouse moves, because the user said so */
  inFront: boolean
  /** The chat it is in, or what went wrong */
  text: string
}

/** A chat or mail app with its switch. */
export type AppState = {
  name: string
  /** Goes through the chats by itself. The others are read while the user looks at them. */
  opens: boolean
  /** Tried on the real app */
  isTested: boolean
  isMail: boolean
  isOpen: boolean
  fromFiles: boolean
  /** Read behind other windows, while the user goes on working */
  staysBehind: boolean
  /** Opened by itself when the user wants it read */
  isInstalled: boolean
  on: boolean
  read: number
  chats: number
  messages: number
  site: string | null
  /** What a Mac has to be told first */
  needs: "disk" | "windows" | null
}

export type Permission = { id: string; name: string; about: string; given: boolean }

export type Pick = { key: string; title: string; unread: boolean; quiet: boolean; never: boolean }
/** Who the user is in an app. `ask` has the people to pick from if the app doesn't say. */
export type Account = { app: string; names: string[]; told: string[]; ask: string[] }
export type Known = { id: string; title: string; app: string; messages: number; newest: number; never: boolean }

/** With "search" it gets only what finds things, for users of a bigger AI */
export type Download = Mind | "search"

export type Status = {
  modelsReady: boolean
  mind: Mind
  /** Bytes still to download for each model */
  downloads: Record<Download, number>
  /** The bigger AI that writes instead, if the user picked one */
  brain: MindId | null
  searchReady: boolean
  engineFailed: boolean
  /** What the user wants to be called, or empty */
  name: string
  /** Went through the setup */
  isSetUp: boolean
  /** If the shortcuts are on */
  magic: boolean
  /** If it may use the mouse */
  atLogin: boolean
  version: string
  /** The newer version that is ready to install */
  update: string | null
  /** If it looks for new versions by itself */
  updates: boolean
  /** If it may count how often it is used. "ask" while the user was not told yet, null if this version can't */
  usage: "on" | "off" | "ask" | null
  /** Came from the Microsoft Store, which also brings the new versions */
  fromStore: boolean
  folders: Folder[]
  /** Reads everything the user has, not only picked folders */
  everything: boolean
  /** Folders it stays away from */
  leftOut: string[]
  counts: { files: number; problems: number; chunks: number; embedded: number }
  progress: { reading: string | null; done: number; total: number; onlineOnly: number; blocked: number; error: string | null }
  /** What is being read from an app right now */
  reading: Reading
  /** How many chats are known */
  people: number
  /** The user wants the files learned soon, also while they work */
  hurries: boolean
  /** A model that is on its way right now */
  coming: { mind: Download; done: number; total: number } | null
  learning: { running: boolean; current: string | null; done: number; left: number; error: string | null }
}

export type Answer =
  | { type: "started"; chat: number }
  | { type: "sources"; sources: Hit[] }
  | { type: "web" }
  /** What it does on a website */
  | { type: "doing"; text: string }
  | { type: "loading" }
  | { type: "text"; text: string }
  | { type: "shown"; shown: Shown }
  | { type: "done" }
  | { type: "error"; message: string }

export const status = () => invoke<Status>("status")
export const addFolder = () => invoke<boolean>("add_folder")
export const removeFolder = (path: string) => invoke<void>("remove_folder", { path })
/** Reads everything the user has from now on. */
export const readEverything = () => invoke<void>("read_everything")
export const leaveOut = () => invoke<boolean>("leave_out")
export const takeBack = (path: string) => invoke<void>("take_back", { path })
export const hurry = (on: boolean) => invoke<void>("hurry", { on })
export const rescan = () => invoke<void>("rescan")
export const problems = () => invoke<Problem[]>("problems")
export const openFile = (path: string) => invoke<void>("open_file", { path })
export const showInFolder = (path: string) => invoke<void>("show_in_folder", { path })
/** How long the AI is waking up already and how long that usually takes, in milliseconds */
export type Waking = { passed: number; usual: number }
export const waking = () => invoke<Waking | null>("waking")
export const stopAnswer = () => invoke<void>("stop_answer")
export const chats = () => invoke<Chat[]>("chats")
export const turns = (chat: number) => invoke<Turn[]>("turns", { chat })
export const deleteChat = (chat: number) => invoke<void>("delete_chat", { chat })
export const memory = (part: MemoryPart) => invoke<string>("memory", { part })
export const saveMemory = (part: MemoryPart, text: string) => invoke<void>("save_memory", { part, text })
export const saveName = (name: string) => invoke<void>("save_name", { name })
export const setUsage = (on: boolean) => invoke<void>("set_usage", { on })
export const setWeb = (on: boolean) => invoke<void>("set_web", { on })
export const setMagic = (on: boolean) => invoke<void>("set_magic", { on })
export const setAtLogin = (on: boolean) => invoke<void>("set_at_login", { on })
export const permissions = () => invoke<Permission[]>("permissions")
export const askPermission = (id: string) => invoke<void>("ask_permission", { id })
export const learn = (start: boolean) => invoke<void>("learn", { start })

export const apps = () => invoke<AppState[]>("apps")
/** Null if the app only shows its chats in front, which needs a yes from the user */
export const appChats = (app: string, inFront: boolean) => invoke<Pick[] | null>("app_chats", { app, inFront })
export const readApp = (app: string, chats: string[], never: string[], unreadToo: boolean) =>
  invoke<void>("read_app", { app, chats, never, unreadToo })
/** Opens the app, or its website if it is not installed. */
export const openApp = (name: string) => invoke<void>("magic_open", { name })
export const readInFront = () => invoke<void>("read_in_front")
export const stopReading = () => invoke<void>("stop_reading")
export const switchApp = (app: string, on: boolean) => invoke<void>("switch_app", { app, on })
export const accounts = () => invoke<Account[]>("accounts")
export const setAccount = (app: string, names: string[]) => invoke<void>("set_account", { app, names })
export const knownChats = () => invoke<Known[]>("known_chats")
export const forgetChat = (id: string, never: boolean) => invoke<void>("forget_chat", { id, never })
export const allowChat = (id: string) => invoke<void>("allow_chat", { id })
export const forgetApp = (app: string) => invoke<void>("forget_app", { app })
export const forgetEverything = () => invoke<void>("forget_everything")

/** Chats are not files, so there is nothing to open. */
export const isChat = (path: string) => path.startsWith("chat:")
/** A document from Google Drive opens in the browser. */
export const isOnline = (path: string) => path.startsWith("drive:")
/** Mails and documents that came through the Google account. Google's rules keep them from other AIs. */
export const isGoogle = ({ path, name }: Hit) => isOnline(path) || (isChat(path) && name.endsWith(" on Gmail"))

export function ask(chat: number | null, message: string, web: boolean, onAnswer: (answer: Answer) => void) {
  const channel = new Channel<Answer>()
  channel.onmessage = onAnswer
  const today = new Date().toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long", year: "numeric" })
  return invoke<void>("ask", { chat, message, today, web, channel })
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

export const connections = () => invoke<Connections>("connections")
export const addGoogleFile = () => invoke<boolean>("add_google_file")
/** Comes back when the user is done on Google's page. */
export const connectGoogle = (wanted: Wanted) => invoke<void>("connect_google", { wanted })
export const stopConnecting = () => invoke<void>("stop_connecting")
/** Google, or else the plan. What came from it is forgotten. */
export const disconnect = (google: boolean) => invoke<void>("disconnect", { google })
export const lookForPlan = (id: PlanId) => invoke<FoundPlan>("look_for_plan", { id })
export const signInPlan = (id: PlanId) => invoke<void>("sign_in_plan", { id })
export const connectPlan = (id: PlanId, wanted: Wanted) => invoke<void>("connect_plan", { id, wanted })
export const readAccounts = () => invoke<void>("read_accounts")
export const finishSetup = () => invoke<void>("finish_setup")
export type Page = "report" | "privacy" | "google-cloud" | "claude-code" | "codex" | "claude-connectors" | "chatgpt-connectors" | "claude-key" | "gemini-key" | "grok-key" | "deepseek-key" | "kimi-key"
export const openPage = (page: Page) => invoke<void>("open_page", { page })

/** The bigger AIs that can write instead of the one on this computer */
export type MindId = "chatgpt" | "claude" | "gemini" | "grok" | "deepseek" | "kimi"
/** `brain` is the one that writes, or null for the AI on this computer. `google` if a Google account is connected */
export type OutsideState = { connected: MindId[]; brain: MindId | null; email: string; google: boolean }
export const outside = () => invoke<OutsideState>("outside")
/** Comes back when the user is done on OpenAI's page. */
export const connectChatgpt = () => invoke<void>("connect_chatgpt")
export const stopChatgpt = () => invoke<void>("stop_chatgpt")
export const connectKey = (mind: MindId, key: string) => invoke<void>("connect_key", { mind, key })
export const disconnectOutside = (mind: MindId) => invoke<void>("disconnect_outside", { mind })
/** Who writes from now on. A Google account can't stay with a bigger AI. */
export const pickBrain = (mind: MindId | null, leaveGoogle = false) => invoke<void>("pick_brain", { mind, leaveGoogle })

export type BrowserState = {
  open: string[]
  known: string[]
  mayUseSites: boolean
  /** Looks on the web when a question fits that better */
  byItself: boolean
  /** Its name and the number it shows */
  asking: [string, string] | null
}
export const isWeb = (path: string) => /^https?:\/\//.test(path)
export const browserState = () => invoke<BrowserState>("browser_state")
export const allowBrowser = (code: string, yes: boolean) => invoke<void>("allow_browser", { code, yes })
export const forgetBrowser = () => invoke<void>("forget_browser")
/** Another AI the user has, that may use the browser too. */
export type AssistantId = "claude" | "chatgpt" | "gemini" | "grok"
export type Assistant = { id: AssistantId; isHere: boolean; isOn: boolean }
export const assistants = () => invoke<Assistant[]>("assistants")
export const connectAssistant = (id: AssistantId, on: boolean) => invoke<void>("connect_assistant", { id, on })
export const copySetup = () => invoke<void>("copy_setup")
export const showExtension = () => invoke<void>("show_extension")

export const isMetered = () => invoke<boolean>("is_metered")
export const pauseDownload = () => invoke<void>("pause_download")

export function useMind(mind: Download, onProgress: (done: number, total: number) => void) {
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

/** A picture from a stored chat, or of the person in it. */
export async function chatPicture(place: string, large: boolean) {
  const bytes = await invoke<ArrayBuffer>("chat_picture", { place, large })
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }))
}

export async function pagePicture(path: string, page: number | null, small = false) {
  const bytes = await invoke<ArrayBuffer>("page_picture", { path, page, small })
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }))
}
