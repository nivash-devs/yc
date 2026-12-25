import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import "@fontsource-variable/geist"
import "@fontsource-variable/newsreader/opsz.css"
import "./styles.css"
import { getCurrentWindow } from "@tauri-apps/api/window"
import App from "./App"
import Pill from "./Pill"

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {getCurrentWindow().label === "pill" ? <Pill /> : <App />}
  </StrictMode>,
)
