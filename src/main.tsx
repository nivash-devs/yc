import { StrictMode } from "react"
import { createRoot } from "react-dom/client"
import "@fontsource-variable/geist"
import "./styles.css"
import { getCurrentWindow } from "@tauri-apps/api/window"
import App from "./App"
import Drawer from "./Drawer"

const label = getCurrentWindow().label

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {label === "panel" ? <Drawer /> : <App />}
  </StrictMode>,
)
