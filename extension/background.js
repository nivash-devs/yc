// Keeps the line to the app on this computer and does what the app asks for. Nothing goes anywhere else.
const PORTS = [47615, 47616, 47617]
const SITES = { origins: ["https://*/*", "http://*/*"] }
const panels = new Set()
/** @type {WebSocket | null} */
let line = null
let isConnecting = false
let state = { is: "off", code: "", sites: false, doing: "", waking: null }

const sleep = (ms) => new Promise((done) => setTimeout(done, ms))
const hex = (bytes) => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, "0")).join("")
const random = (size) => hex(crypto.getRandomValues(new Uint8Array(size)))
const bytes = (text) => new TextEncoder().encode(text)
const idOf = async (key) => hex(await crypto.subtle.digest("SHA-256", bytes(`id|${key}`))).slice(0, 16)

async function proof(key, side, own, theirs) {
  const secret = await crypto.subtle.importKey("raw", bytes(key), { name: "HMAC", hash: "SHA-256" }, false, ["sign"])
  return hex(await crypto.subtle.sign("HMAC", secret, bytes(`${side}|${own}|${theirs}`)))
}

function browserName() {
  const brands = navigator.userAgentData?.brands.map((b) => b.brand) ?? []
  return ["Brave", "Microsoft Edge", "Opera", "Vivaldi", "Google Chrome"].find((b) => brands.includes(b)) ?? "Google Chrome"
}

function show(change) {
  state = { ...state, ...change }
  // Without the app nobody says when it is awake
  if (state.is !== "on") state.waking = null
  for (const panel of panels) panel.postMessage({ type: "state", state })
}

const send = (what) => line?.readyState === WebSocket.OPEN && line.send(JSON.stringify(what))

/** A socket to the app, or nothing if it isn't open. */
const reach = (port) => new Promise((done) => {
  const socket = new WebSocket(`ws://127.0.0.1:${port}`)
  const timer = setTimeout(() => { socket.close(); done(null) }, 2500)
  socket.onopen = () => { clearTimeout(timer); done(socket) }
  socket.onerror = () => { clearTimeout(timer); done(null) }
})

async function connect(isNew = false) {
  if (isConnecting || line && !isNew) return
  isConnecting = true
  try {
    line?.close()
    line = null
    const sites = await chrome.permissions.contains(SITES)
    let { key } = await chrome.storage.local.get("key")
    show({ sites })
    if (!key && !isNew) return show({ is: "new" })
    for (const port of PORTS) {
      const socket = await reach(port)
      if (socket && await greet(socket, isNew ? null : key, sites)) return
      socket?.close()
    }
    if (state.is !== "new") show({ is: "off", code: "" })
  } finally {
    isConnecting = false
  }
}

/** Both sides show that they know the key, so nobody else can pose as the app or as this extension. */
function greet(socket, known, sites) {
  return new Promise(async (done) => {
    const nonce = random(16)
    const key = known ?? random(32)
    let isIn = false
    let isProven = false
    const end = (went) => { isIn ||= went; done(went) }
    const timer = setTimeout(() => !isIn && known && end(false), 8000)
    socket.onclose = () => {
      clearTimeout(timer)
      if (line === socket) line = null
      if (!isIn && !known) show({ is: "new", code: "" })
      else if (isIn && state.is === "on") { show({ is: "off" }); setTimeout(connect, 3000) }
      done(isIn)
    }
    socket.onmessage = async ({ data }) => {
      const heard = JSON.parse(data)
      if (isIn && line === socket) return hear(heard)
      if (heard.type === "challenge" && known) {
        if (heard.proof !== await proof(key, "app", nonce, heard.nonce)) return end(false)
        isProven = true
        socket.send(JSON.stringify({ type: "proof", proof: await proof(key, "browser", nonce, heard.nonce) }))
      }
      // Without its proof it could be anybody who says so
      if (heard.type === "ready" && (isProven || !known)) {
        if (!known) await chrome.storage.local.set({ key })
        line = socket
        clearTimeout(timer)
        show({ is: "on", code: "" })
        if (panels.size) send({ type: "soon" })
        end(true)
      }
      if (heard.type === "unknown" && known) {
        await chrome.storage.local.remove("key")
        show({ is: "new" })
        end(false)
      }
      if (heard.type === "refused") { show({ is: "new", code: "" }); end(false) }
    }
    if (known) return socket.send(JSON.stringify({ type: "hello", key: await idOf(key), nonce, name: browserName(), sites }))
    const code = String(crypto.getRandomValues(new Uint32Array(1))[0] % 10000).padStart(4, "0")
    show({ is: "asking", code })
    socket.send(JSON.stringify({ type: "pair", key, code, name: browserName(), sites }))
  })
}

async function hear(heard) {
  if (heard.type === "unknown") {
    await chrome.storage.local.remove("key")
    show({ is: "new" })
    return line?.close()
  }
  if (heard.type === "answer") {
    if (heard.done) isWatched = false
    for (const panel of panels) panel.postMessage(heard)
    return
  }
  if (heard.type === "waking") return show({ waking: heard.waking && { began: Date.now() - heard.waking.passed, usual: heard.waking.usual } })
  if (heard.type === "beat") return send({ type: "beat" })
  if (heard.type !== "do") return
  if (!Object.hasOwn(DO, heard.what)) return send({ type: "did", id: heard.id, error: "Entopia for Chrome is older than the app. Reload it on the page with your extensions" })
  try {
    show({ doing: WORDS[heard.what] ?? "" })
    send({ type: "did", id: heard.id, result: await DO[heard.what](heard) })
  } catch (error) {
    console.warn("Entopia", heard.what, error)
    send({ type: "did", id: heard.id, error: await inWords(error, heard.tab) })
  } finally {
    show({ doing: "" })
  }
}

const WORDS = { search: "Searching the web", read: "Reading a few pages", open: "Opening a page", click: "Clicking", type: "Typing", look: "Looking at the page" }

/** A website that is open to everybody. Never something in the user's own network. */
function isOpenSite(place) {
  let url
  try { url = new URL(place) } catch { return false }
  const host = url.hostname.toLowerCase().replace(/\.$/, "")
  if (!/^https?:$/.test(url.protocol) || !host.includes(".") || host.startsWith("[")) return false
  return !/^\d+$/.test(host.split(".").at(-1)) && !/(^|\.)(localhost|local|internal|lan|home|localdomain|test)$/.test(host)
}

/** Until there is something to read. Pictures and ads can still be on their way. */
async function loaded(tabId, patience = 12000) {
  const end = Date.now() + patience
  while (Date.now() < end) {
    const tab = await chrome.tabs.get(tabId)
    if (tab.status === "complete" && !tab.pendingUrl) return tab
    const isThere = !tab.pendingUrl && /^https?:/.test(tab.url ?? "") && await chrome.scripting
      .executeScript({ target: { tabId }, func: () => document.readyState !== "loading" && location.href !== "about:blank", injectImmediately: true })
      .then(([r]) => r.result, () => false)
    if (isThere) return tab
    await sleep(60)
  }
  return chrome.tabs.get(tabId)
}

/** Something in plain words that the user may read. */
class Told extends Error {}

/** What Chrome says about a tab, in words that help. */
async function inWords(error, tabId) {
  if (error instanceof Told) return error.message
  const said = String(error?.message ?? error)
  if (/no tab with id|tab was closed/i.test(said) || tabId && !await chrome.tabs.get(tabId).catch(() => null)) return "The tab was closed"
  if (/error page|chrome-error/i.test(said)) return "That website doesn't open. It could be down, or the address is wrong"
  if (/cannot access|cannot be scripted|must request permission/i.test(said)) return "The browser doesn't let me use that page"
  return "That page didn't answer me"
}

/** Pages can change in the middle of a question. Whoever only looks can ask again. */
async function run(tabId, name, args = []) {
  try {
    return await runOnce(tabId, name, args)
  } catch (error) {
    if (["click", "type", "scroll"].includes(name) || /error page|cannot access/i.test(String(error?.message))) throw error
    await sleep(300)
    await loaded(tabId)
    return runOnce(tabId, name, args)
  }
}

async function runOnce(tabId, name, args) {
  await chrome.scripting.executeScript({ target: { tabId }, files: ["page.js"], injectImmediately: true })
  const [{ result }] = await chrome.scripting.executeScript({
    target: { tabId },
    func: (name, args) => globalThis.__entopia[name](...args),
    args: [name, args],
    injectImmediately: true,
  })
  return result
}

/** Which page a tab holds. The same address can be loaded again, so it goes by when that was. */
const page = (tabId) => chrome.scripting
  .executeScript({ target: { tabId }, func: () => performance.timeOrigin, injectImmediately: true })
  .then(([r]) => r.result, () => 0)

/** Does something in a tab, waits until that is through and tells what the page shows then. */
async function doing(tabId, work, isMove = false) {
  // The old page is still there for a moment and must not be taken for the new one
  const old = isMove ? "" : await page(tabId)
  let isLeaving = isMove
  const watch = (id, change) => { if (id === tabId && (change.status === "loading" || change.url)) isLeaving = true }
  chrome.tabs.onUpdated.addListener(watch)
  try {
    // What doesn't work on a page is no reason to give up, something else on it may
    const problem = await work().catch(async (error) => {
      if (isMove || !await chrome.tabs.get(tabId).catch(() => null)) throw error
      return inWords(error, tabId)
    })
    // A click takes a moment to go somewhere
    for (let i = 0; i < 6 && !isLeaving && !problem; i++) await sleep(30)
    // Some only change what is behind the #, then no new page comes
    const isNew = async () => (await page(tabId)) !== old || (await chrome.tabs.get(tabId)).status === "complete"
    let start = Date.now()
    while (isLeaving && Date.now() - start < 12000 && !await isNew()) await sleep(40)
    if (isLeaving) await loaded(tabId)
    start = Date.now()
    let wasLeaving = isLeaving
    while (Date.now() - start < 1500) {
      // It can still leave while this goes on
      if (isLeaving && !wasLeaving) {
        wasLeaving = true
        while (Date.now() - start < 12000 && !await isNew()) await sleep(40)
        await loaded(tabId)
        start = Date.now()
      }
      if (await run(tabId, "still").catch(() => -1) >= 150) break
      await sleep(30)
    }
    return { problem: problem || "", ...await look(tabId) }
  } finally {
    chrome.tabs.onUpdated.removeListener(watch)
  }
}

/** Whoever asks in the panel wants to see what happens. Everybody else goes on with what they do. */
let isWatched = false

/** Until when the user's own search engine is left alone, because it wanted to see a person. */
let isTiredUntil = 0

/** Opens behind the tab the user looks at. */
async function behind(url, active = false) {
  const windows = await chrome.windows.getAll({ windowTypes: ["normal"] })
  const window = windows.find((w) => w.focused) ?? windows[0]
  if (window) return chrome.tabs.create({ url, active, windowId: window.id })
  const { tabs } = await chrome.windows.create({ url, state: "minimized" })
  return tabs[0]
}

async function group(tab) {
  try {
    const [old] = await chrome.tabGroups.query({ title: "Entopia", windowId: tab.windowId })
    const groupId = await chrome.tabs.group({ tabIds: tab.id, ...(old ? { groupId: old.id } : {}) })
    if (!old) await chrome.tabGroups.update(groupId, { title: "Entopia", color: "green" })
  } catch {
    // Some browsers have no groups
  }
}

async function look(tabId) {
  await loaded(tabId)
  return { tab: tabId, ...await run(tabId, "look") }
}

const front = async (tabId) => {
  const tab = await chrome.tabs.update(tabId, { active: true })
  await chrome.windows.update(tab.windowId, { focused: true, ...(await chrome.windows.get(tab.windowId)).state === "minimized" ? { state: "normal" } : {} })
}

const DO = {
  async search({ text }) {
    const tab = await behind("about:blank")
    const spare = `https://duckduckgo.com/?q=${encodeURIComponent(text)}`
    let isSpare = Date.now() < isTiredUntil
    let keeps = false
    let waited = 0
    try {
      // The search engine the user picked in this browser
      await (isSpare ? chrome.tabs.update(tab.id, { url: spare }) : chrome.search.query({ text, tabId: tab.id }))
      let last = { list: [] }
      for (let i = 0; i < 120; i++) {
        await sleep(60)
        const now = await chrome.tabs.get(tab.id)
        if (!/^https?:/.test(now.url ?? "")) continue
        if (isSpare && !now.url.startsWith("https://duckduckgo.com/")) continue
        const next = await run(tab.id, "results").catch(() => last)
        if (next.isCheck && !isSpare) {
          // It isn't sure about this browser right now. Another one is, and nobody has to prove anything
          isSpare = true
          isTiredUntil = Date.now() + 600_000
          await chrome.tabs.update(tab.id, { url: spare })
          i = 0
          continue
        }
        if (next.isCheck) {
          // Only a person may answer that
          if (!keeps) await front(tab.id)
          keeps = true
          if (waited++ > 90) throw new Told("The search wants to know if you're human. Answer that in the browser and ask me again")
          i--
          await sleep(600)
          continue
        }
        if (next.list.length > 2 && next.list.length === last.list.length) return next.list
        last = next
      }
      return last.list
    } finally {
      if (!keeps || waited <= 90) chrome.tabs.remove(tab.id).catch(() => {})
    }
  },

  async read({ urls }) {
    const get = async (url) => {
      if (!isOpenSite(url)) return { url, html: "" }
      const stop = new AbortController()
      const timer = setTimeout(() => stop.abort(), 7000)
      try {
        // Without cookies, so a page never knows who asks
        const answer = await fetch(url, { signal: stop.signal, credentials: "omit", referrerPolicy: "no-referrer" })
        const isText = /text\/(html|plain)|xhtml/.test(answer.headers.get("content-type") ?? "")
        if (!answer.ok || !isText || !isOpenSite(answer.url)) return { url, html: "" }
        return { url, html: (await answer.text()).slice(0, 900_000) }
      } catch {
        return { url, html: "" }
      } finally {
        clearTimeout(timer)
      }
    }
    // The slowest ones aren't worth the wait
    const pages = urls.slice(0, 6).map((url) => ({ url, html: "" }))
    const all = pages.map(async (page) => { page.html = (await get(page.url)).html })
    const enough = async () => {
      const start = Date.now()
      while (Date.now() - start < 2500 || !pages.some((p) => p.html.length > 20_000) && Date.now() - start < 4500) {
        // Two real pages, and not only a door that asks for cookies
        if (pages.filter((p) => p.html.length > 20_000).length > 2 || pages.slice(0, 2).every((p) => p.html.length > 20_000)) return
        await sleep(40)
      }
    }
    await Promise.race([Promise.all(all), enough()])
    return pages.map((page) => ({ ...page }))
  },

  async open({ url }) {
    if (!isOpenSite(url)) throw new Told("I only open websites")
    const tab = await behind(url, isWatched)
    group(tab)
    return doing(tab.id, async () => "", true)
  },

  async go({ tab, url }) {
    if (!isOpenSite(url)) throw new Told("I only open websites")
    return doing(tab, async () => { await chrome.tabs.update(tab, { url }) }, true)
  },

  look: ({ tab }) => look(tab),
  text: async ({ tab }) => (await loaded(tab), run(tab, "text")),
  goods: async ({ tab }) => (await loaded(tab), run(tab, "goods")),
  seek: async ({ tab, want }) => (await loaded(tab), run(tab, "seek", [want])),
  click: ({ tab, at, name }) => doing(tab, () => run(tab, "click", [at, name])),
  type: ({ tab, at, name, text, enter }) => doing(tab, () => run(tab, "type", [at, name, text, enter])),
  scroll: ({ tab }) => doing(tab, () => run(tab, "scroll")),
  back: ({ tab }) => doing(tab, () => chrome.tabs.goBack(tab).then(() => "", () => "There is nothing to go back to")),
  front: ({ tab }) => front(tab).then(() => ""),
  close: ({ tab }) => chrome.tabs.remove(tab).then(() => ""),

  /** The tab the user has in front. */
  async active() {
    const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true })
    return { tab: tab?.id ?? 0, title: tab?.title ?? "", url: tab?.url ?? "" }
  },
}

async function ask({ question, tab, before, id }) {
  const page = tab ? await run(tab, "text").then((page) => ({ tab, ...page }), () => ({})) : {}
  isWatched = true
  send({ type: "ask", id, question, before, page })
}

chrome.runtime.onConnect.addListener((panel) => {
  // Pages can't open this, but it costs nothing to look
  if (panel.name !== "panel" || panel.sender?.id !== chrome.runtime.id) return panel.disconnect()
  panels.add(panel)
  panel.onDisconnect.addListener(() => panels.delete(panel))
  panel.postMessage({ type: "state", state })
  if (!line) connect()
  // Waking up the AI takes longer than answering, so it starts before the question is written
  send({ type: "soon" })
  panel.onMessage.addListener((said) => {
    const { type } = said
    if (type === "connect") connect(true)
    if (type === "retry") connect()
    if (type === "ask") ask(said)
    if (type === "stop") {
      isWatched = false
      send({ type: "stop" })
    }
  })
})

const tellSites = async () => {
  const sites = await chrome.permissions.contains(SITES)
  show({ sites })
  send({ type: "state", sites })
}
chrome.permissions.onAdded.addListener(tellSites)
chrome.permissions.onRemoved.addListener(tellSites)
chrome.windows.onFocusChanged.addListener((id) => id !== chrome.windows.WINDOW_ID_NONE && state.is === "on" && tellSites())
chrome.alarms.create("line", { periodInMinutes: 0.5 })
chrome.alarms.onAlarm.addListener(() => connect())
chrome.runtime.onStartup.addListener(() => connect())
chrome.runtime.onInstalled.addListener(() => connect())
chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true }).catch(() => {})
connect()
