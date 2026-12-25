export const isMac = navigator.userAgent.includes("Mac")

/** The key of Magic Reply, always the one on the right side. */
export const KEY = isMac ? "Option" : "Ctrl"
export const OPEN_KEY = isMac ? "⌘ ⇧ Space" : "Ctrl Shift Space"
export const REPLY_KEY = isMac ? "⌘ ⌥ R" : "Ctrl Alt R"
export const UNDO_KEY = isMac ? "⌘ Z" : "Ctrl Z"
