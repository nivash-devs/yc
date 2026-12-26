// The only place with the name. ?name=Anything shows the page with another one
const NAME = new URLSearchParams(location.search).get("name") || "Ardent"
document.title = NAME
const isMac = navigator.userAgent.includes("Mac")
const KEY = isMac ? "Option" : "Ctrl"
for (const place of document.querySelectorAll("[data-key]")) place.textContent = KEY
for (const place of document.querySelectorAll("[data-name]")) place.textContent = NAME

const REPLY = "Hi Meera,\n\nThe rent is Rs 84,500 and it is due by the 5th of every month. The agreement says the landlord pays for the lift.\n\nArvind"
const CARDS = [
  { who: "Raghunath K", when: "WhatsApp, 18:02", text: "Can your team come at 5 on Monday?", waits: true, photo: "rack", alt: "A rack full of books" },
  { who: "Meera Pillai", when: "WhatsApp, 16:41", text: "The lift mechanic comes Thursday at 11.", waits: true, photo: "lift", alt: "A note on a lift door" },
  { who: "Hackathon squad", when: "Telegram, yesterday", text: "Tara needs the logo by Sunday." },
]
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches
const moves = document.documentElement.classList.contains("moves")
const find = (id) => document.getElementById(id)
const [drawer, typed, key] = [find("drawer"), find("typed"), find("key")]
const pressed = (is) => {
  find("down").hidden = !is
}

const card = (c, at) => `<div class="card" style="--at: ${at}"><div><b>${c.who}</b><span class="dim">${c.when}</span><p>${c.text}</p>${c.waits ? '<span class="wait">Waiting for your answer</span>' : ""}</div>${c.photo ? `<img src="media/${c.photo}.svg" alt="${c.alt}">` : ""}</div>`
const messages = `<div class="pad"><p class="dim">Summarize my WhatsApp messages</p><h4>Messages</h4><div>${CARDS.map(card).join("")}</div></div>`
const SAID = "Open Spotify, any meetings on WhatsApp today, when does the lease end, and open my downloads."
const STEPS = [["Open Spotify", "Opened Spotify"], ["Any meetings on WhatsApp today?"], ["When does the lease end?"], ["Open my downloads", "Opened Downloads"]]
const todo = (at) => STEPS.map(([asked, done], i) => `<li class="${i < at ? "done" : i === at ? "now" : ""}"><i></i>${i < at && done ? done : asked}</li>`).join("")
const doing = (at) => `<div class="pad"><p class="dim">${SAID}</p><ul class="todo">${todo(at)}</ul></div>`
const answers = `<div class="pad"><p class="dim">${SAID}</p><ul class="todo"><li class="done"><i></i>Opened Spotify and Downloads</li></ul><section><h4>Messages</h4><p>Yes, one. Raghunath wants to move the visit to 5 pm.</p>${card(CARDS[0])}</section><section><h4>Answer</h4><p>The lease ends on 28 February 2027.</p><p class="dim">From Rent_Agreement_Indiranagar.pdf, page 3</p></section></div>`
const note = (text, busy) => `<div class="note ${busy ? "busy" : ""}"><i></i><p>${text}</p></div>`
const listening = '<div class="pad"><h4>Listening</h4><div class="line"><span></span></div><p class="dim">Let go when you&rsquo;re done</p></div>'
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
    const words = REPLY.split(/(?<=\s)/)
    for (const word of calm ? [REPLY] : words) {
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
}

function go(way) {
  const mine = ++turn
  pressed(false)
  for (const button of document.querySelectorAll("[data-way]")) button.setAttribute("aria-pressed", button.dataset.way === way)
  return ways[way](() => mine === turn)
}

for (const button of document.querySelectorAll("[data-way]")) {
  button.addEventListener("click", async () => {
    const way = button.dataset.way
    touched = true
    stopTour()
    if (way === "hold") {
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
  for (const title of document.querySelectorAll("h1, main > section > .wrap > h2, .head h2, .words h2, .questions h2")) {
    if (title.classList.contains("whole")) continue
    title.innerHTML = title.innerHTML.trim().split(/ +/).map((word, at) => `<span class="word" style="--at: ${at}"><span>${word}</span></span>`).join(" ")
    whenSeen(title, enter, 0.2)
  }
  for (const place of document.querySelectorAll("[data-rise]")) whenSeen(place, enter, 0.12)
}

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
  await wait(1100)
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
const TIMES = { twice: 5600, hold: 9800, once: 3600 }
const stopTour = () => tabs.classList.remove("touring")
async function tour() {
  for (const way of calm ? ["twice"] : ["twice", "hold", "once"]) {
    if (touched) return
    await press(way === "twice" ? 2 : 1)
    if (touched) return
    tabs.classList.add("touring")
    tabs.style.setProperty("--time", `${TIMES[way]}ms`)
    const ended = wait(TIMES[way])
    go(way)
    if (way === "hold") pressed(true)
    await ended
  }
  if (touched || calm) return
  stopTour()
  hide()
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
