const isMac = navigator.userAgent.includes("Mac")
const KEY = isMac ? "Option" : "Ctrl"
for (const place of document.querySelectorAll("[data-key]")) place.textContent = KEY

// The made-up inbox. Every mail has its answer
const MAILS = [
  { who: "Meera Pillai", about: "Rent and the lift", when: "16:41", text: "Hi Arvind, how much is the rent again and when is it due? Also, who pays for the lift?", reply: "Hi Meera,\n\nThe rent is Rs 84,500 and it is due by the 5th of every month. The agreement says the landlord pays for the lift.\n\nArvind" },
  { who: "Kaveri Traders", about: "Invoice for December", when: "15:20", text: "Hello, we can't find what we billed you for FB-1042. Could you send the amount and the date?", reply: "Hello,\n\nFB-1042 came to Rs 29,500 and is dated 11 December.\n\nArvind" },
  { who: "Raghunath K", about: "Gate passes for Monday", when: "14:02", text: "How many people are coming on Monday, and which gate do they need?", reply: "Hi Raghunath,\n\nFour of us are coming on Monday. We need gate 2, the van doesn't fit through gate 1.\n\nArvind" },
  { who: "Dev Shah", about: "Re: Shelves", when: "11:37", text: "Do the new shelves fit next to the window? I forgot how wide that wall is.", reply: "Hi Dev,\n\nThey fit. The wall is 3.2 m wide and the shelves need 2.7 m.\n\nArvind" },
  { who: "City Library", about: "Your book is due", when: "09:15", text: "Your book is due tomorrow. Would you like to keep it for two more weeks?", reply: "Hello,\n\nYes please, I'd like to keep it for two more weeks.\n\nArvind" },
  { who: "Tara Menon", about: "Offer letter, signed", when: "Friday", text: "Signed and attached. When do I start, and who do I ask for on the first day?", reply: "Hi Tara,\n\nYou start on 4 January at 9:30. Ask for Meera at the front desk.\n\nArvind" },
]
let mail = MAILS[0]
const CARDS = [
  { who: "Raghunath K", when: "WhatsApp, 18:02", text: "Can your team come at 5 on Monday?", waits: true, photo: "rack", alt: "A rack full of books" },
  { who: "Meera Pillai", when: "WhatsApp, 16:41", text: "The lift mechanic comes Thursday at 11.", waits: true, photo: "lift", alt: "A note on a lift door" },
  { who: "Hackathon squad", when: "Telegram, yesterday", text: "Tara needs the logo by Sunday." },
]
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches
const moves = document.documentElement.classList.contains("moves")
const find = (id) => document.getElementById(id)
const [drawer, typed, key] = [find("drawer"), find("typed"), find("key")]
const plain = (text) => text.replace(/[&<>"]/g, (c) => `&#${c.charCodeAt(0)};`)
function openMail(next) {
  mail = next
  const texts = { subject: mail.about, face: mail.who[0], from: mail.who, when: mail.when, body: mail.text, typed: "" }
  for (const [id, text] of Object.entries(texts)) find(id).textContent = text
  find("list").replaceChildren(...MAILS.map((m) => {
    const row = document.createElement("li")
    row.innerHTML = `<button type="button" ${m === mail ? 'aria-current="true"' : ""}><b>${m.who}</b><span>${m.about}</span></button>`
    row.firstChild.addEventListener("click", () => {
      stop()
      openMail(m)
    })
    return row
  }))
}
const pressed = (is) => {
  find("stage").classList.toggle("pressed", is)
}

const card = (c, at) => `<div class="card" style="--at: ${at}"><div><b>${c.who}</b><span class="dim">${c.when}</span><p>${c.text}</p>${c.waits ? '<span class="wait">Waiting for your answer</span>' : ""}</div>${c.photo ? `<img src="media/${c.photo}.svg" alt="${c.alt}">` : ""}</div>`
const messages = `<div class="pad"><p class="dim">Summarize my WhatsApp messages</p><h4>Messages</h4><div>${CARDS.map(card).join("")}</div></div>`
const SAID = "Open Spotify, any meetings on WhatsApp today, when does the lease end, and open my downloads."
const STEPS = [["Open Spotify", "Opened Spotify"], ["Any meetings on WhatsApp today?"], ["When does the lease end?"], ["Open my downloads", "Opened Downloads"]]
const todo = (at) => STEPS.map(([asked, done], i) => `<li class="${i < at ? "done" : i === at ? "now" : ""}"><i></i>${i < at && done ? done : asked}</li>`).join("")
const doing = (at) => `<div class="pad"><p class="dim">${SAID}</p><ul class="todo">${todo(at)}</ul></div>`
const answers = `<div class="pad"><p class="dim">${SAID}</p><ul class="todo"><li class="done"><i></i>Opened Spotify and Downloads</li></ul><section><h4>Messages</h4><p>Yes, one. Raghunath wants to move the visit to 5 pm.</p>${card(CARDS[0])}</section><section><h4>Answer</h4><p>The lease ends on 28 February 2027.</p><p class="dim">From Rent_Agreement_Indiranagar.pdf, page 3</p></section></div>`
const logo = (motion = "") => `<svg class="logo ${motion}" viewBox="34 34 444 444" aria-hidden="true">${document.querySelector(".logo").innerHTML}</svg>`
const note = (text, busy) => `<div class="note">${logo(busy ? "think" : "")}<p>${text}</p></div>`
const listening = `<div class="hears">${logo("listen")}<div><h4>Listening</h4><p class="dim">Let go when you&rsquo;re done</p></div></div>`
const menu = `<div class="menu"><h4>Tell me everything you want done</h4><ul><li><span>Reply</span><span class="dim">Reads the message and writes back</span></li><li><span>Sum up</span><span class="dim">What this page says and wants from you</span></li><li><span>Fix my text</span><span class="dim">Spelling and grammar, same words</span></li></ul><p class="dim">Or hold right ${KEY} and talk</p></div>`
find("still").innerHTML = messages

let turn = 0
const wait = (ms) => new Promise((done) => setTimeout(done, calm ? 0 : ms))
const show = (html) => {
  drawer.innerHTML = html
  drawer.classList.remove("out")
}
const hide = () => drawer.classList.add("out")
const press = async (times) => {
  for (let i = 0; i < times; i++) {
    pressed(true)
    await wait(110)
    pressed(false)
    await wait(110)
  }
}

const ways = {
  async twice(alive) {
    typed.textContent = ""
    show(note("Reading the message", true))
    await wait(1000)
    if (!alive()) return
    show(note("Writing", true))
    for (const word of calm ? [mail.reply] : mail.reply.split(/(?<=\s)/)) {
      if (!alive()) return
      typed.textContent += word
      await wait(48)
    }
    show(note("Check it, then send it"))
    await wait(2600)
    if (alive()) hide()
  },
  async hold(alive) {
    show(listening)
    await wait(1900)
    if (!alive()) return
    pressed(false)
    for (let at = 0; at < STEPS.length; at++) {
      show(doing(at))
      await wait(850)
      if (!alive()) return
    }
    show(answers)
  },
  async once() {
    show(menu)
  },
  // It moves the mouse to what you name. What can't be undone is only pointed at
  async click(alive) {
    show(listening)
    await wait(1500)
    if (!alive()) return
    pressed(false)
    // Phones have no room for the list
    if (find("list").offsetWidth) {
      await pointAt(find("list").children[1].firstChild, "Click the invoice from Kaveri", alive, () => openMail(MAILS[1]))
      await wait(500)
    }
    if (!alive()) return
    typed.textContent = ""
    for (const word of mail.reply.split(/(?<=\s)/)) {
      if (!alive()) return
      typed.textContent += word
      await wait(40)
    }
    await wait(600)
    if (!alive()) return
    await pointAt(find("send"), "Click send", alive)
  },
}

const pointer = find("pointer")
async function pointAt(place, said, alive, then) {
  const desk = pointer.parentElement.getBoundingClientRect()
  const at = place.getBoundingClientRect()
  if (!at.width) return show(note("I can't see that here"))
  show(`<div class="pad"><p class="dim">${plain(said)}</p><p>Looking for it</p></div>`)
  pointer.classList.add("on")
  await wait(350)
  if (!alive()) return
  pointer.style.transform = `translate(${at.left - desk.left + Math.min(at.width * 0.6, 150)}px, ${at.top - desk.top + at.height * 0.55}px)`
  await wait(950)
  if (!alive()) return
  pointer.classList.add("down")
  await wait(420)
  pointer.classList.remove("down")
  if (!alive()) return
  then?.()
  show(`<div class="pad"><p class="dim">${plain(said)}</p><p>${then ? "Clicked" : "It's right here. Sending is up to you"}</p></div>`)
}

// What people type into the field under the desktop. It knows this small made-up world, and does the parts in order
const FACTS = [
  [/lease.*(end|over|until|expire)|when.*lease/, "The lease ends on 28 February 2027.", "From Rent_Agreement_Indiranagar.pdf, page 3"],
  [/notice/, "60 days, in writing.", "From Rent_Agreement_Indiranagar.pdf, page 3"],
  [/rent.*(go|rise|up|increase|renew)/, "It rises by 7 percent when you renew.", "From Rent_Agreement_Indiranagar.pdf, page 3"],
  [/rent/, "Rs 84,500, due by the 5th of every month.", "From Rent_Agreement_Indiranagar.pdf, page 1"],
  [/lift|elevator/, "The landlord pays for it. The mechanic comes Thursday at 11.", "From Rent_Agreement_Indiranagar.pdf and WhatsApp"],
  [/invoice|1042|kaveri|bill/, "FB-1042 came to Rs 29,500, dated 11 December.", "From Kaveri_FB-1042.pdf"],
  [/meeting|calendar|free|busy|today|tomorrow|plans?\b/, "One. Raghunath wants to move Monday's visit to 5 pm.", "From WhatsApp and your calendar"],
  [/logo|tara|hackathon/, "Tara needs the logo by Sunday.", "From Telegram, yesterday"],
]
const named = (text) => text.replace(/^(my|the|up)\s+/i, "").replace(/^./, (c) => c.toUpperCase())
function understand(said) {
  const starts = "open|launch|start|click|press|point|reply|answer|write|when|what|who|how|where|is|are|do|does|any|summari[sz]e|sum|show|tell|read|find"
  return said.split(new RegExp(`\\s*(?:,|;|\\?|\\band then\\b|\\bthen\\b|\\band\\b)\\s*(?=(?:${starts})\\b)|\\s*[?.!]\\s*$`, "i")).map((s) => s.replace(/^(and|please|then)\s+/i, "").trim()).filter(Boolean).slice(0, 6).map((asked) => {
    const low = asked.toLowerCase()
    const open = asked.match(/^(?:open|launch|start)\s+(.{2,40})$/i)
    if (open) return { asked, done: `Opened ${plain(named(open[1]))}` }
    const click = low.match(/^(?:click|press|point at|point to)\s+(?:on\s+)?(?:the\s+)?(.+)$/)
    if (click) return { asked, click: click[1] }
    if (/\b(reply|answer|respond|write back)\b/.test(low)) return { asked, reply: true }
    if (/waiting|messages?\b|whatsapp|chats?\b|going on|summari|sum up|missed|new\b/.test(low)) return { asked, cards: true }
    const fact = FACTS.find(([is]) => is.test(low))
    return { asked, answer: fact ? `<p>${fact[1]}</p><p class="dim">${fact[2]}</p>` : `<p>Nothing about that is on this made-up desktop.</p><p class="dim">On yours it would look through your files and chats</p>` }
  })
}
async function tell(said) {
  const parts = understand(said)
  if (!parts.length) return
  const mine = ++turn
  const alive = () => mine === turn
  pressed(false)
  tabsOff()
  const list = (at) => `<ul class="todo">${parts.map((p, i) => `<li class="${i < at ? "done" : i === at ? "now" : ""}"><i></i>${i < at && p.done ? p.done : plain(p.asked)}</li>`).join("")}</ul>`
  for (let at = 0; at < parts.length; at++) {
    show(`<div class="pad"><p class="dim">${plain(said)}</p>${list(at)}</div>`)
    await wait(620)
    if (!alive()) return
  }
  const results = parts.map((p) => p.cards ? `<section><h4>Messages</h4><div>${CARDS.map(card).join("")}</div></section>` : p.answer ? `<section><h4>Answer</h4>${p.answer}</section>` : "").join("")
  const did = parts.filter((p) => p.done)
  if (results || did.length) show(`<div class="pad"><p class="dim">${plain(said)}</p>${did.length ? `<ul class="todo">${did.map((p) => `<li class="done"><i></i>${p.done}</li>`).join("")}</ul>` : ""}${results}</div>`)
  for (const part of parts) {
    if (!part.reply && !part.click) continue
    if (results || did.length) await wait(1500)
    if (!alive()) return
    if (part.reply) await ways.twice(alive)
    else {
      const low = part.click
      const row = MAILS.findIndex((m) => low.split(/\W+/).some((w) => w.length > 3 && `${m.who} ${m.about}`.toLowerCase().includes(w)))
      if (/send/.test(low)) await pointAt(find("send"), part.asked, alive)
      else if (row >= 0) await pointAt(find("list").children[row].firstChild, part.asked, alive, () => openMail(MAILS[row]))
      else show(note("I can't see that here"))
    }
  }
}
const tabsOff = () => {
  touched = true
  stopTour()
  pointer.classList.remove("on")
  for (const button of document.querySelectorAll("[data-way]")) button.setAttribute("aria-pressed", false)
}
const stop = () => {
  turn++
  tabsOff()
  hide()
}
find("tell").addEventListener("submit", (event) => {
  event.preventDefault()
  tell(find("told").value.trim() || find("told").placeholder)
})
for (const idea of document.querySelectorAll(".ideas button")) {
  idea.addEventListener("click", () => {
    find("told").value = idea.textContent
    tell(idea.textContent)
  })
}
find("send").addEventListener("click", () => {
  if (typed.textContent) show(note("Sent. That was you, it never presses send"))
})

function go(way) {
  const mine = ++turn
  pressed(false)
  pointer.classList.remove("on")
  if (way !== "click" && mail !== MAILS[0] && !touched) openMail(MAILS[0])
  for (const button of document.querySelectorAll("[data-way]")) {
    button.setAttribute("aria-pressed", button.dataset.way === way)
    if (button.dataset.way === way) tabs.scrollTo({ left: button.offsetLeft - 20, behavior: calm ? "auto" : "smooth" })
  }
  return ways[way](() => mine === turn)
}

for (const button of document.querySelectorAll("[data-way]")) {
  button.addEventListener("click", async () => {
    const way = button.dataset.way
    touched = true
    stopTour()
    if (way === "hold" || way === "click") {
      go(way)
      pressed(true)
      return
    }
    await press(way === "twice" ? 2 : 1)
    go(way)
  })
}

// One tap, two taps or holding it, with the real key and with the one on the page
const toDemo = () => {
  if (scrollY < innerHeight * 0.5) setTimeout(() => find("demo").scrollIntoView(), 650)
}
let touched = false
let isDown = false
let isHeld = false
let holding
let single
function down() {
  if (isDown) return
  isDown = true
  touched = true
  stopTour()
  isHeld = false
  pressed(true)
  holding = setTimeout(() => {
    isHeld = true
    clearTimeout(single)
    single = undefined
    go("hold")
    pressed(true)
  }, 370)
}
function up() {
  if (!isDown) return
  isDown = false
  pressed(false)
  clearTimeout(holding)
  if (isHeld) return
  if (single) {
    clearTimeout(single)
    single = undefined
    go("twice")
    return
  }
  single = setTimeout(() => {
    single = undefined
    if (drawer.classList.contains("out")) go("once")
    else {
      turn++
      hide()
    }
  }, 420)
}
openMail(MAILS[0])
const isKey = (event) => event.code === (isMac ? "AltRight" : "ControlRight")
addEventListener("keydown", (event) => {
  if (!isKey(event) || event.repeat) return
  down()
  toDemo()
})
addEventListener("keyup", (event) => isKey(event) && up())
addEventListener("blur", up)
key.addEventListener("pointerdown", (event) => {
  key.setPointerCapture(event.pointerId)
  down()
  toDemo()
})
key.addEventListener("pointerup", up)
key.addEventListener("pointercancel", up)
key.addEventListener("contextmenu", (event) => event.preventDefault())
key.addEventListener("keydown", (event) => ["Enter", " "].includes(event.key) && !event.repeat && down())
key.addEventListener("keyup", (event) => ["Enter", " "].includes(event.key) && up())

// The right download first
if (isMac) {
  const [first, other] = [document.querySelector("[data-download]"), document.querySelector("[data-other]")]
  first.href = document.querySelector("#mac .button").href
  first.textContent = "Download for Mac"
  other.href = "#download"
  other.textContent = "Get it for Windows"
}

// Everything below starts when it comes into view
const whenSeen = (place, start, threshold = 0.35) => {
  const watcher = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) return
    watcher.disconnect()
    start(place)
  }, { threshold })
  watcher.observe(place)
}
const isSeen = (place) => {
  const { top, bottom } = place.getBoundingClientRect()
  return bottom > innerHeight * 0.25 && top < innerHeight * 0.75
}
const untilSeen = async (place) => {
  while (!isSeen(place) || document.hidden) await wait(300)
}
const enter = (place) => place.classList.add("in")

// Headlines come up word by word
if (moves) {
  for (const title of document.querySelectorAll("h1, main > section > .wrap > h2, .head h2, .words h2, .download h2, .questions h2")) {
    if (title.classList.contains("whole")) continue
    title.innerHTML = title.innerHTML.trim().split(/ +/).map((word, at) => `<span class="word" style="--at: ${at}"><span>${word}</span></span>`).join(" ")
    whenSeen(title, enter, 0.2)
  }
  for (const place of document.querySelectorAll("[data-rise]")) whenSeen(place, enter, 0.12)
}

// The stones make a little room for the mouse
const stage = find("stage")
const stones = [...stage.querySelectorAll("use")].slice(0, 6)
const REACH = 210
if (moves && matchMedia("(hover: hover)").matches) {
  const middles = stones.map((stone) => {
    const { x, y, width, height } = stone.getBBox()
    return [x + width / 2, y + height / 2]
  })
  const push = (stone, x, y) => {
    stone.style.setProperty("--mx", x.toFixed(1))
    stone.style.setProperty("--my", y.toFixed(1))
  }
  stage.addEventListener("pointermove", (event) => {
    const box = stage.getBoundingClientRect()
    const [x, y] = [34 + ((event.clientX - box.left) / box.width) * 444, 34 + ((event.clientY - box.top) / box.height) * 444]
    stones.forEach((stone, i) => {
      const [dx, dy] = [middles[i][0] - x, middles[i][1] - y]
      const far = Math.hypot(dx, dy) || 1
      const by = (Math.max(0, 1 - far / REACH) * 34) / far
      push(stone, dx * by, dy * by)
    })
  })
  stage.addEventListener("pointerleave", () => stones.forEach((stone) => push(stone, 0, 0)))
}
whenSeen(document.querySelector(".big"), (big) => big.classList.add("arrive"), 0.3)

// A question comes in, the key goes down, the answer is there
const CHATS = [
  ["how much is the rent again?", "Rs 84,500, due by the 5th."],
  ["who pays for the lift?", "The landlord does."],
  ["what did FB-1042 come to?", "Rs 29,500."],
]
async function chat() {
  const [asked, reply] = find("chat").children
  if (calm) {
    [asked.textContent, reply.textContent] = CHATS[0]
    asked.classList.add("in")
    reply.classList.add("in")
    return
  }
  await wait(1900)
  for (let at = 0; at < CHATS.length * 3; at++) {
    await untilSeen(find("chat"))
    const [question, answer] = CHATS[at % CHATS.length]
    asked.textContent = question
    enter(asked)
    await wait(1000)
    if (!isDown) await press(2)
    reply.textContent = ""
    enter(reply)
    for (const word of answer.split(/(?<=\s)/)) {
      reply.textContent += word
      await wait(85)
    }
    await wait(2300)
    if (at === CHATS.length * 3 - 1) return
    reply.classList.remove("in")
    await wait(90)
    asked.classList.remove("in")
    await wait(420)
  }
}
chat()

// Shows all three ways once, unless someone was faster
const tabs = document.querySelector(".tabs")
const TIMES = { twice: 5600, hold: 9800, click: 7600 }
const stopTour = () => tabs.classList.remove("touring")
async function tour() {
  for (const way of calm ? ["twice"] : ["twice", "hold", "click"]) {
    if (touched) return
    await press(way === "twice" ? 2 : 1)
    if (touched) return
    tabs.classList.add("touring")
    tabs.style.setProperty("--time", `${TIMES[way]}ms`)
    const ended = wait(TIMES[way])
    go(way)
    if (way !== "twice") pressed(true)
    await ended
  }
  if (touched || calm) return
  stopTour()
  hide()
  pointer.classList.remove("on")
  for (const button of tabs.children) button.setAttribute("aria-pressed", button.dataset.way === "twice")
}
whenSeen(document.querySelector(".desktop"), () => touched || tour())

// Three questions to the same page
const FOUND = [["when does the lease end?", "28 February 2027."], ["how much notice do we give?", "60 days."], ["how much does the rent go up?", "7 percent."]]
async function search(sheet) {
  const [question, answer, source] = sheet.querySelector(".ask").children
  const marks = sheet.querySelectorAll("mark")
  const away = (is, ...places) => places.forEach((place) => place.classList.toggle("away", is))
  for (let at = 0; at < FOUND.length * 2 + 1; at++) {
    await untilSeen(sheet)
    away(true, question, answer, source)
    marks.forEach((mark) => mark.classList.remove("on"))
    await wait(at ? 320 : 250)
    ;[question.textContent, answer.textContent] = FOUND[at % FOUND.length]
    away(false, question)
    await wait(700)
    marks[at % FOUND.length].classList.add("on")
    await wait(600)
    away(false, answer)
    await wait(160)
    away(false, source)
    await wait(2500)
  }
}
if (moves) {
  find("sheet").querySelectorAll("mark.on").forEach((mark) => mark.classList.remove("on"))
  for (const place of find("sheet").querySelector(".ask").children) place.classList.add("away")
  whenSeen(find("sheet"), search)
}

// The replies get ready one after the other
whenSeen(find("messages"), async () => {
  const still = find("still")
  enter(still)
  await wait(1700)
  for (const state of still.querySelectorAll(".wait")) {
    state.classList.add("writing")
    state.textContent = "Writing"
    await wait(1500)
    state.classList.replace("writing", "ready")
    state.textContent = "Reply ready"
    await wait(350)
  }
}, 0.4)

// How each app is read
const HOW = {
  opens: (app) => `Press Read my ${app} and it goes through the chats you pick. No password, no login.`,
  mail: (app) => `It reads the ${app} you have open, and has the replies ready in the morning.`,
  along: (app) => `Scroll through ${app} yourself and it reads along.`,
  files: () => "PDFs, scans, photos, Word, Excel, PowerPoint. Pick a folder, it notices what changes.",
}
const names = find("names")
let isPicked = false
function pick(button) {
  for (const other of names.querySelectorAll("button")) other.setAttribute("aria-pressed", other === button)
  find("how").textContent = HOW[button.dataset.how](button.textContent)
}
pick(names.querySelector("button"))
for (const button of names.querySelectorAll("button")) {
  const choose = () => {
    isPicked = true
    pick(button)
  }
  button.addEventListener("click", choose)
  button.addEventListener("pointerenter", (event) => event.pointerType === "mouse" && choose())
}
whenSeen(names, async () => {
  for (const at of calm ? [] : [6, 9, 0]) {
    await wait(2600)
    if (isPicked) return
    pick(names.querySelectorAll("button")[at])
  }
})

// Says what comes next, because the computer will ask
for (const link of document.querySelectorAll('a[href*="/releases/"]')) {
  link.addEventListener("click", () => {
    const forMac = link.href.endsWith(".dmg")
    find("started-how").textContent = forMac
      ? "Your Mac will say it can't check this app. Open System Settings, then Privacy & Security, and press Open Anyway."
      : "Windows will say it protected your PC, because the app is new. Press More info, then Run anyway."
    find("warning").innerHTML = forMac
      ? "<b>Privacy &amp; Security</b><p>The app was blocked to protect your Mac.</p><span>Open Anyway</span>"
      : "<b>Windows protected your PC</b><p>Microsoft Defender SmartScreen prevented an unrecognised app from starting.</p><u>More info</u><span>Run anyway</span>"
    find("warning").className = `warning ${forMac ? "mac" : "windows"}`
    find("again").href = link.href
    find("started").showModal()
  })
}
for (const link of document.querySelectorAll("#menu a")) link.addEventListener("click", () => find("menu").hidePopover())

const wifi = find("wifi")
const setWifi = (isOn) => {
  wifi.setAttribute("aria-checked", isOn)
  find("private").classList.toggle("off", !isOn)
}
wifi.addEventListener("click", () => setWifi(wifi.getAttribute("aria-checked") !== "true"))
whenSeen(wifi, async () => {
  await wait(700)
  setWifi(false)
}, 1)
