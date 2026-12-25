// The only place with the name. ?name=Anything shows the page with another one
const NAME = new URLSearchParams(location.search).get("name") || "Ardent"
document.title = NAME
const isMac = navigator.userAgent.includes("Mac")
const KEY = isMac ? "Option" : "Ctrl"
for (const place of document.querySelectorAll("[data-key]")) place.textContent = KEY
for (const place of document.querySelectorAll("[data-name]")) place.textContent = NAME

const REPLY = "Hi Meera,\n\nThe rent is Rs 84,500 and it is due by the 5th of every month. The agreement says the landlord pays for the lift.\n\nArvind"
const CARDS = [
  { who: "Raghunath K", when: "WhatsApp, 18:02", text: "Asks if your team can come at 5 pm on Monday instead of 11, and how many gate passes to arrange.", waits: true, photo: "rack", alt: "A rack full of books" },
  { who: "Meera Pillai", when: "WhatsApp, 16:41", text: "The lift mechanic comes on Thursday at 11 and someone has to be there.", waits: true, photo: "lift", alt: "A note on a lift door" },
  { who: "Hackathon squad", when: "Telegram, yesterday", text: "Tara has finished the slides and still needs the logo by Sunday." },
]
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches
const find = (id) => document.getElementById(id)
const [drawer, typed, key] = [find("drawer"), find("typed"), find("key")]
const pressed = (is) => {
  find("down").hidden = !is
}

const card = (c) => `<div class="card"><div><b>${c.who}</b><span class="dim">${c.when}</span><p>${c.text}</p>${c.waits ? '<span class="wait">Waiting for your answer</span>' : ""}</div>${c.photo ? `<img src="media/${c.photo}.svg" alt="${c.alt}">` : ""}</div>`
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
let isDown = false
let isHeld = false
let holding
let single
function down() {
  if (isDown) return
  isDown = true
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

// Shows it once by itself when the window comes into view, unless someone was faster
const seen = new IntersectionObserver(async ([entry]) => {
  if (!entry.isIntersecting) return
  seen.disconnect()
  if (turn) return
  await press(2)
  if (!turn) go("twice")
}, { threshold: 0.35 })
seen.observe(document.querySelector(".desktop"))
