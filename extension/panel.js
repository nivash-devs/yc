const SITES = { origins: ["https://*/*", "http://*/*"] }
const $ = (id) => document.getElementById(id)
const form = document.querySelector("form")
let background
let state = { is: "off", code: "", sites: false }
/** The answer being written */
let current = null
/** What was asked and answered so far, so "and how old is it" makes sense */
let turns = []
/** The page beside the panel */
let tab = null

const CONNECT = {
  off: ["Entopia isn't open", "Open Entopia on this computer and it connects by itself. Don't have it yet? It's free on our website.", "Try again"],
  new: ["Connect it to Entopia", "Open Entopia on this computer, then press Connect. You'll see the same number in both places.", "Connect"],
  asking: ["Does Entopia show this number?", "Press Allow in Entopia if it does.", ""],
}
const FIRST = "Thinking"
const WAKING = "Waking up the AI"
const IDEAS = ["Play a space documentary on YouTube", "How tall is Mount Everest?", "Find a football under 1000 on Amazon"]
const PAGE_IDEAS = ["Summarize this page", "What are the key points here?"]

const make = (tag, className, text) => {
  const el = document.createElement(tag)
  if (className) el.className = className
  if (text) el.textContent = text
  return el
}
const icon = (name) => {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg")
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use")
  use.setAttribute("href", `#${name}`)
  svg.append(use)
  return svg
}
/** Its stones light up one after the other. That only works on real ones, not on a reference to them. */
const thinking = () => {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg")
  svg.setAttribute("viewBox", "34 34 444 444")
  svg.setAttribute("class", "logo think")
  svg.append(...[...$("stones").children].map((el) => el.cloneNode(true)))
  return svg
}
const isPage = (url) => /^https?:\/\//.test(url ?? "")
const hostOf = (url) => new URL(url).hostname.replace(/^www\./, "")
const isPageOn = () => Boolean(tab) && $("here").getAttribute("aria-pressed") === "true"

function draw() {
  const isOn = state.is === "on"
  $("connect").hidden = isOn
  $("talk").hidden = $("write").hidden = !isOn
  if (!isOn) {
    const [title, text, button] = CONNECT[state.is]
    $("connect-title").textContent = title
    $("connect-text").textContent = text
    $("connect-button").textContent = button
    $("connect-button").hidden = !button
    $("code").hidden = state.is !== "asking"
    $("code").textContent = state.code
    if (current) finish("Entopia was closed")
  }
  const isEmpty = $("answers").childElementCount === 0
  $("sites").hidden = state.sites
  $("empty").hidden = !state.sites || !isEmpty
  $("fresh").hidden = !isOn || isEmpty
  $("question").disabled = !state.sites
  const isTyped = $("question").value.trim() !== ""
  const isStop = Boolean(current) && !isTyped
  $("send").disabled = !state.sites || !isTyped && !current
  $("send").setAttribute("aria-label", isStop ? "Stop" : "Ask")
  $("send").querySelector("use").setAttribute("href", isStop ? "#square" : "#up")
  $("here").hidden = !tab
  $("question").placeholder = isPageOn() ? "Ask about this page or anything else" : "Ask anything, or say what to do"
  if (tab) {
    $("here").querySelector("span").textContent = tab.title || hostOf(tab.url)
    $("here").title = isPageOn() ? "It can read this page. Click to leave it out" : "It leaves this page out. Click to let it read it"
  }
  drawIdeas()
  drawWaking()
}

function left(ms) {
  const seconds = ms / 1000
  if (seconds > 90) return `about ${Math.ceil(seconds / 60)} minutes left`
  if (seconds > 5) return `about ${Math.ceil(seconds / 5) * 5} seconds left`
  return seconds > 0 ? "a few seconds left" : "almost there"
}

/** How long it still takes until the AI can answer. Under the step that waits for it, or over the question that isn't asked yet. */
function drawWaking() {
  const step = current?.steps.lastElementChild
  const isStep = [FIRST, WAKING].includes(step?.dataset.text)
  $("waking").hidden = !state.waking || Boolean(current) && !isStep
  if (step) step.querySelector("span").textContent = step.dataset.text
  if (!isStep && $("waking").parentElement !== $("write")) $("write").prepend($("waking"))
  if ($("waking").hidden) return
  const { began, usual } = state.waking
  const passed = Math.max(0, Date.now() - began)
  const part = passed / usual
  // The last bit slows down, so a bar that was too quick never stands still at the end
  const share = Math.round(1000 * (part < 0.9 ? part : 1 - 0.1 * Math.exp((0.9 - part) / 0.3))) / 10
  const text = `${WAKING}, ${left(usual - passed)}`
  const [line, bar] = $("waking").children
  line.hidden = isStep
  line.textContent = text
  if (isStep) step.querySelector("span").textContent = text
  bar.firstElementChild.style.width = `${share}%`
  bar.setAttribute("aria-valuenow", String(Math.round(share)))
  if (isStep && current.steps.nextElementSibling !== $("waking")) current.steps.after($("waking"))
}

function drawIdeas() {
  const ideas = [...(isPageOn() ? PAGE_IDEAS : []), ...IDEAS].slice(0, 4)
  if ($("ideas").dataset.has === ideas.join()) return
  $("ideas").dataset.has = ideas.join()
  $("ideas").replaceChildren(...ideas.map((idea) => {
    const item = make("li")
    const button = make("button", "", idea)
    button.addEventListener("click", () => ask(idea))
    item.append(button)
    return item
  }))
}

/** Bold words, lists and the numbers of the sources. Everything is put in as text, so a page can't sneak anything in. */
function write(into, text, sources) {
  const inline = (line) => line.split(/(\*\*[^*]+\*\*|\s?\[\d+\])/).filter(Boolean).map((part) => {
    const at = part.match(/^\s?\[(\d+)\]$/)
    if (at) {
      const source = sources[at[1] - 1]
      const cite = make(isPage(source?.url) ? "a" : "span", "cite", at[1])
      if (isPage(source?.url)) Object.assign(cite, { href: source.url, target: "_blank", rel: "noreferrer", title: source.name })
      return cite
    }
    return part.startsWith("**") ? make("strong", "", part.slice(2, -2)) : part
  })
  const blocks = []
  for (const line of text.trim().split("\n")) {
    const listed = line.match(/^\s*(?:([-*•])|\d+[.)])\s+(.*)/)
    const kind = listed ? (listed[1] ? "UL" : "OL") : "P"
    if (!line.trim()) continue
    const block = kind !== "P" && blocks.at(-1)?.tagName === kind ? blocks.at(-1) : make(kind)
    if (blocks.at(-1) !== block) blocks.push(block)
    if (listed) {
      const item = make("li")
      item.append(...inline(listed[2]))
      block.append(item)
    } else block.append(...inline(line))
  }
  into.replaceChildren(...blocks)
}

function showSources(into, sources) {
  const seen = new Set()
  const real = sources.map((s, i) => ({ ...s, at: i + 1 })).filter((s) => !seen.has(s.url || s.name) && seen.add(s.url || s.name))
  into.replaceChildren(...real.map(({ name, url, at }) => {
    const item = make("li")
    // Never anything but a real page
    const link = make(isPage(url) ? "a" : "span")
    if (isPage(url)) Object.assign(link, { href: url, target: "_blank", rel: "noreferrer" })
    const text = make("span")
    text.append(make("b", "", name), make("small", "", isPage(url) ? hostOf(url) : "Your files"))
    link.append(make("i", "", String(at)), text)
    item.append(link)
    return item
  }))
  into.hidden = !real.length
}

function add(question) {
  const item = make("li")
  const parts = { item, steps: make("ol", "steps"), answer: make("div", "answer"), sources: make("ol", "sources"), ends: make("div", "ends") }
  parts.sources.hidden = parts.ends.hidden = true
  item.append(make("h3", "", question), parts.steps, parts.answer, parts.sources, parts.ends)
  $("answers").append(item)
  return parts
}

function step(text) {
  const last = current.steps.lastElementChild
  if (last?.dataset.text === text) return
  // Until the app says what it does
  if (last?.dataset.text === FIRST) last.remove()
  else if (last) {
    last.querySelector("svg").replaceWith(icon("check"))
    last.querySelector("span").textContent = last.dataset.text
  }
  const line = make("li")
  line.dataset.text = text
  line.append(thinking(), make("span", "", text))
  current.steps.append(line)
}

/** What it did goes behind one line once it is through, with how long it took. */
function fold({ steps, ends, answer }, seconds) {
  const count = steps.childElementCount
  for (const svg of steps.querySelectorAll(".think")) svg.replaceWith(icon("check"))
  for (const line of steps.children) line.querySelector("span").textContent = line.dataset.text
  const details = make("details")
  details.append(make("summary", "", `${count} ${count === 1 ? "step" : "steps"}, ${seconds < 10 ? seconds.toFixed(1) : Math.round(seconds)} s`))
  steps.replaceWith(details)
  details.append(steps)
  ends.prepend(details)
  const copy = make("button", "icon")
  Object.assign(copy, { title: "Copy", ariaLabel: "Copy" })
  copy.append(icon("copy"))
  copy.addEventListener("click", async () => {
    await navigator.clipboard.writeText(answer.innerText)
    copy.replaceChildren(icon("check"))
    setTimeout(() => copy.replaceChildren(icon("copy")), 1200)
  })
  if (answer.childElementCount) ends.append(copy)
  ends.hidden = false
}

function finish(problem) {
  if (!current) return
  const { question, text, list, item, ends } = current
  fold(current, (performance.now() - current.began) / 1000)
  if (problem) {
    const line = make("p", "problem", /[.!?]$/.test(problem) ? problem : `${problem}.`)
    item.insertBefore(line, ends)
    const again = make("button", "again", "Try again")
    again.addEventListener("click", () => ask(question))
    ends.append(again)
  } else if (text) {
    turns = [...turns, { question, answer: text, sources: list }].slice(-12)
    chrome.storage.session.set({ turns })
  }
  $("said").textContent = problem ?? text
  current = null
}

const toEnd = (isSure = false) => {
  const talk = $("talk")
  if (isSure || talk.scrollHeight - talk.scrollTop - talk.clientHeight < 160) talk.scrollTop = talk.scrollHeight
}

function hear(heard) {
  if (heard.type === "state") state = heard.state
  if (heard.type === "answer" && heard.id === current?.id) {
    if (heard.doing) step(heard.doing)
    if (heard.sources) {
      current.list = heard.sources
      showSources(current.sources, heard.sources)
    }
    if (heard.text) current.text += heard.text
    if (heard.text || heard.sources) write(current.answer, current.text, current.list)
    if (heard.done) finish(heard.error)
    toEnd()
  }
  draw()
}

function connect() {
  background = chrome.runtime.connect({ name: "panel" })
  background.onMessage.addListener(hear)
  // The browser stops the background part now and then
  background.onDisconnect.addListener(() => setTimeout(connect, 500))
}

function stop() {
  background.postMessage({ type: "stop" })
  finish(current?.text ? undefined : "Stopped")
}

function ask(question) {
  if (current) stop()
  const parts = add(question)
  current = { id: crypto.randomUUID(), question, text: "", list: [], began: performance.now(), ...parts }
  step(FIRST)
  background.postMessage({ type: "ask", id: current.id, question, tab: isPageOn() ? tab.id : null, before: turns.slice(-3).map(({ question, answer }) => ({ question, answer })) })
  draw()
  toEnd(true)
}

async function lookAtTab() {
  const [now] = await chrome.tabs.query({ active: true, currentWindow: true })
  const next = isPage(now?.url) ? { id: now.id, title: now.title, url: now.url } : null
  // Another page is another choice
  if (next?.id !== tab?.id) $("here").setAttribute("aria-pressed", "true")
  tab = next
  draw()
}

$("connect-button").addEventListener("click", () => background.postMessage({ type: state.is === "new" ? "connect" : "retry" }))
$("allow").addEventListener("click", () => chrome.permissions.request(SITES).then(lookAtTab))
$("here").addEventListener("click", () => {
  $("here").setAttribute("aria-pressed", String(!isPageOn()))
  draw()
})
$("fresh").addEventListener("click", () => {
  if (current) stop()
  turns = []
  chrome.storage.session.remove("turns")
  $("write").prepend($("waking"))
  $("answers").replaceChildren()
  draw()
  $("question").focus()
})
form.addEventListener("submit", (event) => {
  event.preventDefault()
  const question = $("question").value.trim()
  if (!question) {
    if (current) stop()
    return draw()
  }
  $("question").value = ""
  ask(question)
})
$("question").addEventListener("input", draw)
$("question").addEventListener("keydown", (event) => {
  if (event.key !== "Enter" || event.shiftKey || event.isComposing) return
  event.preventDefault()
  if ($("question").value.trim()) form.requestSubmit()
})
setInterval(() => state.waking && drawWaking(), 250)
chrome.tabs.onActivated.addListener(lookAtTab)
chrome.tabs.onUpdated.addListener((id, change, { active }) => active && (change.title || change.url) && lookAtTab())

// What was said before the panel was closed is still there
const { turns: before = [] } = await chrome.storage.session.get("turns")
for (const { question, answer, sources } of before) {
  const parts = add(question)
  parts.steps.remove()
  write(parts.answer, answer, sources)
  showSources(parts.sources, sources)
}
turns = before
connect()
await lookAtTab()
toEnd(true)
$("question").focus()
