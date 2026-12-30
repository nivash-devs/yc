export const isMac = navigator.userAgent.includes("Mac")

/** The left one writes the answer. The right one opens the drawer, or listens while it is held. */
export const KEY = isMac ? "Option" : "Alt"
export const OPEN_KEY = isMac ? "⌘ ⇧ Space" : "Ctrl Shift Space"
export const REPLY_KEY = isMac ? "⌘ ⌥ R" : "Ctrl Alt R"
export const UNDO_KEY = isMac ? "⌘ Z" : "Ctrl Z"
