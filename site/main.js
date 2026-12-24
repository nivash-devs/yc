const demo = document.querySelector("#demo")

const showView = (name) => {
  for (const view of demo.querySelectorAll(".view")) view.hidden = view.id !== `view-${name}`
  for (const button of demo.querySelectorAll(".chat-list button")) {
    if (button.dataset.view === name) button.setAttribute("aria-current", "true")
    else button.removeAttribute("aria-current")
  }
}

// Opens a source beside the answer. No name closes it
const showSource = (view, name) => {
  const preview = view.querySelector(".preview")
  preview.hidden = !name
  view.classList.toggle("with-preview", Boolean(name))
  for (const page of preview.querySelectorAll("[data-page]")) {
    if (!name) continue
    page.hidden = page.dataset.page !== name
    const label = preview.querySelector("[data-label]")
    if (!page.hidden && label) label.textContent = page.dataset.name
  }
  for (const source of view.querySelectorAll(".source")) {
    source.setAttribute("aria-pressed", String(source.dataset.doc === name))
  }
}

demo.addEventListener("click", (event) => {
  const button = event.target.closest("button")
  if (!button) return
  const view = button.closest(".view")
  demo.classList.add("used")
  if (button.dataset.view) {
    showView(button.dataset.view)
    // The starter that was pressed is gone now, so keep the keyboard in the list
    if (button.closest(".starters")) demo.querySelector(".chat-list [aria-current]").focus()
  }
  if (button.dataset.doc) showSource(view, button.dataset.doc)
  if ("close" in button.dataset) {
    showSource(view, null)
    view.querySelector(".source").focus()
  }
})

// The draft is on the page already. Pressing the keys writes it again, word by word
const draft = document.querySelector("#draft")
let count = 0
for (const line of draft.children) {
  const words = line.textContent.split(" ")
  line.textContent = ""
  words.forEach((word, i) => {
    const span = document.createElement("span")
    span.textContent = word
    span.style.setProperty("--n", count++)
    line.append(span, i < words.length - 1 ? " " : "")
  })
}

const write = () => {
  draft.classList.remove("writing")
  void draft.offsetWidth
  draft.classList.add("writing")
}
const press = document.querySelector("#press")
press.addEventListener("click", write)
new IntersectionObserver((entries, observer) => {
  if (!entries.some((entry) => entry.isIntersecting)) return
  observer.disconnect()
  press.classList.add("pressed")
  write()
}, { threshold: 1 }).observe(press)

// The video
const film = document.querySelector("#film")
const video = document.querySelector("#launch")
const play = document.querySelector(".play")
fetch("media/launch.mp4", { method: "HEAD" })
  .then((answer) => {
    film.hidden = !answer.ok
    if (!answer.ok) return
    video.poster = "media/launch.jpg"
    video.controls = false
    play.hidden = false
  })
  .catch(() => {})
play.addEventListener("click", () => {
  play.hidden = true
  video.controls = true
  video.play()
  video.focus()
})
