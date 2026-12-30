// Runs inside a page only when the user asked for something there. It tells what is on the page and does one step at a time.
// It never reads or fills in passwords and card numbers, whatever it is told.
globalThis.__entopia ??= (() => {
  const SECRET = /^(current-password|new-password|one-time-code|cc-.*)$/
  const CHOICES = ["checkbox", "radio", "switch", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "treeitem"]
  const WRITTEN = ["text", "search", "email", "url", "tel", "number", "password", "date", "time", "datetime-local", "month", "week", ""]
  let found = []

  const clean = (text) => (text ?? "").replace(/\s+/g, " ").trim()

  function kindOf(el) {
    const tag = el.tagName
    const role = el.getAttribute("role")
    if (tag === "INPUT") {
      if (WRITTEN.includes(el.getAttribute("type")?.toLowerCase() ?? "")) return "box"
      if (["checkbox", "radio"].includes(el.type)) return "choice"
      return ["submit", "button", "image", "reset"].includes(el.type) ? "button" : null
    }
    if (tag === "TEXTAREA" || el.isContentEditable && !el.parentElement?.isContentEditable) return "box"
    if (["textbox", "searchbox"].includes(role) && el.isContentEditable) return "box"
    if (tag === "SELECT") return "choice"
    if (CHOICES.includes(role)) return "choice"
    if (tag === "BUTTON" || tag === "SUMMARY" || role === "button") return "button"
    // A wiki links to pages that nobody has written yet
    if (tag === "A" && /does not exist|page missing/i.test(el.title)) return "text"
    if (tag === "A" && el.hasAttribute("href") || role === "link") return "link"
    if (/^H[1-4]$/.test(tag) || role === "heading") return "heading"
    return null
  }

  function isSecret(el) {
    if (el.tagName !== "INPUT" && el.tagName !== "TEXTAREA") return false
    const said = `${el.name} ${el.id} ${el.placeholder} ${el.getAttribute("aria-label") ?? ""}`.toLowerCase()
    return el.type === "password" || (el.autocomplete ?? "").split(" ").some((a) => SECRET.test(a)) || /passw|passcode|\bcvv|\bcvc|card.?num|\botp\b|aadhaar/.test(said)
  }

  function nameOf(el) {
    const by = el.getAttribute("aria-labelledby")?.split(" ").map((id) => el.getRootNode().getElementById?.(id)?.innerText)
    const label = el.labels?.[0]?.innerText
    const isBox = kindOf(el) === "box"
    const picture = () => el.querySelector("img[alt]:not([alt='']), svg[aria-label]")
    const tries = [
      el.getAttribute("aria-label"),
      by?.filter(Boolean).join(" "),
      label,
      isBox ? el.getAttribute("placeholder") ?? el.getAttribute("aria-placeholder") : el.innerText,
      el.title,
      el.tagName === "INPUT" && !isBox ? el.value || el.alt : "",
      isBox ? "" : picture()?.alt ?? picture()?.getAttribute("aria-label"),
      isBox ? el.name : "",
    ]
    return clean(tries.find((t) => clean(t))).slice(0, 170)
  }

  function stateOf(el, kind) {
    if (kind === "box") return isSecret(el) ? "" : clean(el.value ?? el.innerText).slice(0, 80)
    if (el.tagName === "SELECT") return clean(el.selectedOptions[0]?.text).slice(0, 60)
    if (el.disabled || el.getAttribute("aria-disabled") === "true") return "can't be pressed"
    const on = el.getAttribute("aria-checked") ?? el.getAttribute("aria-pressed") ?? (typeof el.checked === "boolean" ? String(el.checked) : null)
    if (on !== null) return on === "true" ? "on" : "off"
    if (el.getAttribute("aria-selected") === "true") return "picked"
    return ""
  }

  // Banners that ask about cookies. Nobody agrees to anything here, they are read past
  let banners = []

  function findBanners() {
    const some = document.querySelectorAll("dialog[open], [role='dialog'], [role='alertdialog'], [aria-modal='true'], [id*='cookie' i], [class*='cookie' i], [id*='consent' i], [class*='consent' i], [id*='gdpr' i]")
    banners = [...some].filter((el) => {
      const said = el.innerText ?? ""
      const isOver = el.matches("dialog, [role*='dialog'], [aria-modal]") || ["fixed", "sticky", "absolute"].includes(getComputedStyle(el).position)
      return isOver && said.length < 4000 && !el.querySelector("main, article") && /cookie|consent|your privacy|personal data|datenschutz/i.test(said) && /accept|agree|allow|got it|\bok\b|akzeptieren|accepter|aceptar/i.test(said)
    })
  }

  const isShown = (el) => {
    if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false
    const hidden = el.closest("[aria-hidden='true'], [inert]")
    // A banner can switch off the whole page behind it
    if (!hidden) return true
    const length = hidden.innerText?.length ?? 0
    return banners.length > 0 && length > 1000 || length > 0.8 * document.body.innerText.length
  }

  /** If the site wants to see a person first. Only a person may answer that. */
  function gate() {
    const text = document.body?.innerText ?? ""
    if (text.length > 1500) return ""
    const said = `${document.title} ${text}`.toLowerCase().replace(/’/g, "'")
    if (/access (to this page )?(has been |is )?denied|(been|temporarily|you are|you're) blocked|blocked by network|403 forbidden|not available in your (country|region)/.test(said)) return "blocked"
    const asks = /(you're|you are|if you're|if you are) (a |not a )?(human|robot|bot)|human verification|not a (ro)?bot|unusual (traffic|activity)|checking (if|your browser)|security (verification|check)|just a moment|press (&|and) hold|characters you see|complete the captcha|solve (this|the) (captcha|puzzle)|pardon our interruption/.test(said)
    const frames = [...document.querySelectorAll("iframe[src]")].filter((f) => /captcha|challenges\.cloudflare|arkoselabs|datadome/.test(f.src))
    return asks || text.length < 400 && frames.some((f) => f.getBoundingClientRect().height > 60) ? "human" : ""
  }

  /** Where the site's own search goes, with {q} for the words. Works for boxes that are still folded away too. */
  function searchAddress() {
    const isOwn = (url) => {
      const last = (host) => host.split(".").slice(-2).join(".")
      return /^https?:$/.test(url.protocol) && last(url.hostname) === last(location.hostname)
    }
    const names = /^(q|query|search|searchterm|search_query|searchtext|term|keywords?|k|s|text|_nkw|field-keywords)$/i
    for (const form of document.querySelectorAll("form")) {
      if ((form.getAttribute("method") ?? "get").toLowerCase() !== "get" || !form.getAttribute("action")) continue
      const box = [...form.elements].find((el) => el.tagName === "INPUT" && ["search", "text"].includes(el.type) && names.test(el.name))
      if (!box) continue
      try {
        const url = new URL(form.getAttribute("action"), location.href)
        if (!isOwn(url)) continue
        url.searchParams.set(box.name, "ENTOPIAQ")
        return url.href.replace("ENTOPIAQ", "{q}")
      } catch {}
    }
    for (const script of document.querySelectorAll("script[type='application/ld+json']")) {
      const said = script.textContent.replace(/\\\//g, "/").match(/"(https?:[^"]*)\{search_term[^}]*\}([^"]*)"/)
      try {
        if (said && isOwn(new URL(said[1]))) return `${said[1]}{q}${said[2]}`
      } catch {}
    }
    return ""
  }

  function look() {
    const items = []
    found = []
    findBanners()
    // The page around it can be dimmed while something asks for an answer
    const dialogs = [...document.querySelectorAll("dialog[open], [role='dialog'], [aria-modal='true']")].filter((d) => isShown(d) && !banners.some((b) => b.contains(d) || d.contains(b)))
    const dialog = dialogs.filter((d) => d.getBoundingClientRect().height > 60).at(-1)
    const bottom = innerHeight * 3
    let more = false
    const add = (el, kind, name) => {
      const last = items.at(-1)
      if (!name || last?.name === name && (kind === "text" || last.kind === kind)) return
      found.push(el)
      items.push({
        kind, name, at: found.length - 1, id: `${el.id} ${el.getAttribute("name") ?? ""} ${el.type ?? ""} ${el.getAttribute("role") ?? ""}`.trim(),
        state: kind === "text" || kind === "heading" ? "" : stateOf(el, kind), secret: kind === "box" && isSecret(el),
      })
    }
    const walk = (el) => {
      if (items.length > 400 || ["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "svg"].includes(el.tagName) || el.id === "entopia-mark" || banners.includes(el)) return
      if (el.nodeType === 1 && !isShown(el) && el !== document.body) return
      const box = el.getBoundingClientRect?.()
      const isFlat = !box || box.width < 3 || box.height < 3
      if (box && !isFlat) {
        if (box.bottom < -40) return
        if (box.top > bottom) return void (more = true)
      }
      const kind = kindOf(el)
      if (kind && !isFlat) {
        const inside = kind === "heading" && el.querySelector("a[href], button")
        if (!inside) return add(el, kind, nameOf(el))
      }
      const children = [...(el.shadowRoot ?? el).children]
      const hasUsable = (el.shadowRoot ?? el).querySelector?.("a[href], button, input, textarea, select, [role], [contenteditable], h1, h2, h3, h4")
      const text = clean(el.innerText)
      if (!hasUsable && !isFlat && text && (text.length <= 160 || !children.length)) return add(el, "text", text.slice(0, 240))
      const own = clean([...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.data).join(" "))
      if (own && !isFlat) add(el, "text", own.slice(0, 240))
      if (el.tagName === "SLOT") el.assignedElements().forEach(walk)
      children.forEach(walk)
    }
    walk(dialog ?? document.body)
    // Something empty over the page, like a sign that it is loading
    if (dialog && !items.length) walk(document.body)
    return { title: document.title, url: location.href, items, more, gate: gate(), search: searchAddress() }
  }

  // Shows what it touches, for whoever is watching
  function mark(el) {
    document.getElementById("entopia-mark")?.remove()
    const at = el.getBoundingClientRect()
    const ring = document.createElement("div")
    ring.id = "entopia-mark"
    Object.assign(ring.style, {
      position: "fixed", left: `${at.left - 4}px`, top: `${at.top - 4}px`, width: `${at.width + 8}px`, height: `${at.height + 8}px`,
      border: "2px solid #3fbf8f", borderRadius: "8px", zIndex: 2147483647, pointerEvents: "none", boxSizing: "border-box",
    })
    document.documentElement.append(ring)
    setTimeout(() => ring.remove(), 900)
  }

  function take(at, name) {
    const el = found[at]
    if (!el?.isConnected) return null
    // Pages change while the AI thinks
    return nameOf(el).startsWith(name.slice(0, 40)) || el.innerText?.includes(name.slice(0, 40)) ? el : null
  }

  function click(at, name) {
    const el = take(at, name)
    if (!el) return "It isn't there anymore"
    if (isSecret(el)) return "That box is for the user"
    el.scrollIntoView({ block: "center", behavior: "instant" })
    mark(el)
    const { left, top, width, height } = el.getBoundingClientRect()
    const with_ = { bubbles: true, cancelable: true, composed: true, view: window, clientX: left + width / 2, clientY: top + height / 2, button: 0 }
    // A new tab would open in front of the user
    const link = el.closest("a[href]") ?? el.querySelector("a[href]")
    if (link?.target && link.target !== "_self") link.target = "_self"
    el.dispatchEvent(new PointerEvent("pointerdown", { ...with_, pointerId: 1, isPrimary: true }))
    el.dispatchEvent(new MouseEvent("mousedown", with_))
    el.focus?.()
    el.dispatchEvent(new PointerEvent("pointerup", { ...with_, pointerId: 1, isPrimary: true }))
    el.dispatchEvent(new MouseEvent("mouseup", with_))
    const inner = el.tagName === "A" || el.click && kindOf(el) !== "link" ? el : link ?? el
    inner.click()
    return ""
  }

  function type(at, name, text, enter) {
    const el = take(at, name)
    if (!el) return "It isn't there anymore"
    if (isSecret(el)) return "That box is for the user"
    if (kindOf(el) !== "box") return "Nothing can be written there"
    el.scrollIntoView({ block: "center", behavior: "instant" })
    mark(el)
    el.focus()
    if (el.isContentEditable) {
      getSelection().selectAllChildren(el)
      document.execCommand("insertText", false, text)
    } else {
      // Frameworks watch the real setter, not the one they put over it
      const kind = el.tagName === "TEXTAREA" ? HTMLTextAreaElement : HTMLInputElement
      Object.getOwnPropertyDescriptor(kind.prototype, "value").set.call(el, text)
      el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, data: text, inputType: "insertText" }))
      el.dispatchEvent(new Event("change", { bubbles: true }))
    }
    if (clean(el.value ?? el.innerText) !== clean(text)) return "The text didn't go in"
    // Enter would send it in a chat
    if (!enter || el.isContentEditable) return ""
    const key = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true, composed: true }
    const goesOn = el.dispatchEvent(new KeyboardEvent("keydown", key)) && el.dispatchEvent(new KeyboardEvent("keypress", key))
    el.dispatchEvent(new KeyboardEvent("keyup", key))
    if (goesOn && el.form) el.form.requestSubmit()
    return ""
  }

  function scroll() {
    const before = scrollY
    scrollBy({ top: innerHeight * 2, behavior: "instant" })
    if (scrollY !== before) return ""
    const boxes = [...document.querySelectorAll("main, [role='main'], div")].filter((d) => d.scrollHeight > d.clientHeight + 200 && d.clientHeight > innerHeight / 2 && /auto|scroll/.test(getComputedStyle(d).overflowY))
    boxes.at(-1)?.scrollBy({ top: innerHeight * 2, behavior: "instant" })
    return boxes.length ? "" : "That is the end of the page"
  }

  // Clocks run slowly in a tab nobody looks at, so whoever asks keeps the time. This only notes when something came or went
  let last = performance.now()
  new MutationObserver((all) => {
    if (all.some((m) => [...m.addedNodes, ...m.removedNodes].some((n) => n.id !== "entopia-mark"))) last = performance.now()
  }).observe(document.documentElement, { childList: true, subtree: true })

  /** For how long the page has stood still, or -1 if there is nothing on it yet. */
  const still = () => document.readyState !== "loading" && (document.body?.innerText.length ?? 0) > 40 ? performance.now() - last : -1

  /** What a shop has, with prices, straight from the page. Every thing is a link with a price beside it. */
  function goods() {
    const PRICE = /(?:₹|Rs\.?|INR|\$|US\$|€|£)\s?\d(?:[\d.,]*\d)?|\d(?:[\d.,]*\d)?\s?(?:€|₹)/
    const list = []
    const seen = new Set()
    for (const link of document.querySelectorAll("a[href]")) {
      if (list.length > 40) break
      const title = clean(link.querySelector("h2, h3, [role='heading']")?.innerText || link.closest("h2, h3")?.innerText || link.innerText || link.title || link.querySelector("img[alt]")?.alt)
      if (title.length < 15 || title.length > 400 || PRICE.test(title.slice(0, 12)) || !isShown(link)) continue
      let block = link
      let price = null
      for (let i = 0; i < 9 && block.parentElement && !price; i++) {
        block = block.parentElement
        if (block.innerText.length > 1500) break
        price = clean(block.innerText.replace(title, " ")).match(PRICE)
      }
      if (!price) continue
      const url = link.href.split("#")[0]
      const key = title.slice(0, 60).toLowerCase()
      if (seen.has(key) || seen.has(url)) continue
      seen.add(key).add(url)
      list.push({ name: title.slice(0, 200), price: price[0], url, isAd: /\b(sponsored|ad|anzeige)\b/i.test(block.innerText.slice(0, 200)) })
    }
    return list
  }

  /** A link by its name, wherever it is on the page, also in a menu that is closed. */
  function seek(want) {
    const words = (name) => name.toLowerCase().replace(/['’]/g, "").split(/[^\p{L}\p{N}]+/u).filter(Boolean)
    let best = null
    for (const link of document.querySelectorAll("a[href]")) {
      if (!/^https?:$/.test(link.protocol) || link.href.split("#")[0] === location.href.split("#")[0]) continue
      const name = clean(link.getAttribute("aria-label") || link.textContent)
      const said = words(name)
      const path = words(decodeURI(link.pathname).split("/").filter(Boolean).at(-1) ?? "")
      const isPath = path.join() === want.join()
      const isNamed = said.length <= want.length + 2 && want.every((w) => said.includes(w))
      if (!isPath && !isNamed) continue
      // The same name twice is most often the same page
      const isOwn = link.host === location.host
      const worth = (said.join() === want.join() ? 8 : 0) + (isPath ? 5 : 0) + (isNamed ? 3 : 0) + (isOwn ? 2 : 0) - Math.min(said.length, 9) / 10
      if (worth >= 5 && (!best || worth > best.worth)) best = { name: name.slice(0, 80), url: link.href, worth }
    }
    return best
  }

  function text() {
    const main = [...document.querySelectorAll("article, main, [role='main']")].filter(isShown).map((el) => el.innerText).sort((a, b) => b.length - a.length)[0]
    const all = (main?.trim().length > 600 ? main : document.body.innerText) ?? ""
    return { title: document.title, url: location.href, text: all.slice(0, 80000) }
  }

  /** The links a page of search results has, whichever search engine it is. */
  function results() {
    const own = location.hostname.split(".").slice(-2).join(".")
    const real = (href) => {
      const url = new URL(href, location.href)
      const inside = url.searchParams.get("url") ?? url.searchParams.get("q") ?? url.searchParams.get("uddg")
      if (url.hostname.endsWith(own) && /^https?:/.test(inside ?? "")) return new URL(inside)
      const packed = url.pathname.startsWith("/ck/") && url.searchParams.get("u")
      if (packed) return new URL(atob(packed.slice(2).replace(/-/g, "+").replace(/_/g, "/")))
      return url
    }
    const list = []
    for (const link of document.querySelectorAll("a[href]")) {
      const heading = link.querySelector("h2, h3, [role='heading']") ?? link.closest("h2, h3")
      const title = clean((heading ?? link).innerText)
      let url
      try { url = real(link.href) } catch { continue }
      if (!heading && link.innerText.trim().length < 25 || !title || !isShown(link)) continue
      if (!/^https?:$/.test(url.protocol) || url.hostname.endsWith(own) || /creativecommons\.org$/.test(url.hostname)) continue
      if (link.closest("#tads, #tadsb, #bottomads, [data-text-ad], .b_ad, [data-testid='ad'], #search-ad") || /aclk|adurl|y\.js/.test(link.href)) continue
      url.hash = ""
      // The line with the address leads to the same page, but the heading says what it is called
      const old = list.findIndex((r) => r.url === url.href)
      if (old >= 0 && (!heading || list[old].hasHeading)) continue
      // The block around it says in a few words what is there
      let block = link
      while (block.parentElement && block.parentElement.innerText.length < 700 && block.parentElement.querySelectorAll("h2, h3").length < 2) block = block.parentElement
      const says = (line) => line.length > 20 && line !== title && !/›|:\/\//.test(line)
      const about = clean(block.innerText.split("\n").map(clean).filter(says).join(" ")).slice(0, 500)
      const found = { url: url.href, title: title.slice(0, 160), about, hasHeading: Boolean(heading) }
      if (old >= 0) list[old] = found
      else list.push(found)
    }
    const best = list.filter((r) => r.hasHeading)
    const isCheck = /\/sorry\/|captcha|\/challenge/.test(location.href) || /unusual traffic|are you a robot|verify you are human/i.test(document.body.innerText.slice(0, 3000))
    return { isCheck: isCheck && best.length < 3, list: (best.length > 2 ? best : list).slice(0, 8) }
  }

  return { look, click, type, scroll, text, results, still, goods, seek }
})()
