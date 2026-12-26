import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import "@fontsource-variable/geist"
import "@fontsource-variable/newsreader/opsz.css"
import "./styles.css"
import { getCurrentWindow } from "@tauri-apps/api/window"
import App from "./App"
import Drawer from "./Drawer"
import Pointer from "./Pointer"

const label = getCurrentWindow().label

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {label === "panel" ? <Drawer /> : label === "pointer" ? <Pointer /> : <App />}
  </StrictMode>,
)
