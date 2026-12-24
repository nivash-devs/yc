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
}

export type Folder = { path: string; files: number; missing: boolean }
export type Problem = { name: string; path: string; error: string }

export type Status = {
  modelsReady: boolean
  searchReady: boolean
  engineFailed: boolean
  folders: Folder[]
  counts: { files: number; problems: number; chunks: number; embedded: number }
  progress: { reading: string | null; done: number; total: number; onlineOnly: number; blocked: number; error: string | null }
}

export type Answer =
  | { type: "hits"; hits: Hit[] }
  | { type: "loading" }
  | { type: "text"; text: string }
  | { type: "done" }
  | { type: "error"; message: string }

export const status = () => invoke<Status>("status")
export const addFolder = () => invoke<boolean>("add_folder")
export const removeFolder = (path: string) => invoke<void>("remove_folder", { path })
export const rescan = () => invoke<void>("rescan")
export const problems = () => invoke<Problem[]>("problems")
export const openFile = (fileId: number) => invoke<void>("open_file", { fileId })
export const showInFolder = (fileId: number) => invoke<void>("show_in_folder", { fileId })
export const stopAnswer = () => invoke<void>("stop_answer")

export function ask(question: string, onAnswer: (answer: Answer) => void) {
  const channel = new Channel<Answer>()
  channel.onmessage = onAnswer
  return invoke<void>("ask", { question, channel })
}

export function downloadModels(onProgress: (done: number, total: number) => void) {
  const channel = new Channel<{ done: number; total: number }>()
  channel.onmessage = ({ done, total }) => onProgress(done, total)
  return invoke<void>("download_models", { channel })
}

export async function pagePicture(fileId: number, page: number | null) {
  const bytes = await invoke<ArrayBuffer>("page_picture", { fileId, page })
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }))
}
