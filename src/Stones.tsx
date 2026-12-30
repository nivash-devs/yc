import { useEffect, useId, useRef, useState, type PointerEvent } from "react"
import { KEY } from "./keys"
import { MIDDLE, STONES } from "./Logo"

/** Where each stone lies in the drawing, and how big it is about */
const CENTER = 256
const HOMES = [
  { x: 308, y: 115 },
  { x: 402, y: 218 },
  { x: 367, y: 360 },
  { x: 204, y: 393 },
  { x: 100, y: 294 },
  { x: 154, y: 124 },
]
const RADIUS = 52
const MIDDLE_RADIUS = 56
/** Pulls a stone home, and slows it down */
const PULL = 34
const BRAKE = 2.4
const FASTEST = 2600
const BURST = 1500

type Body = { x: number; y: number; vx: number; vy: number; turn: number; spin: number }

const still = (): Body => ({ x: 0, y: 0, vx: 0, vy: 0, turn: 0, spin: 0 })
const within = (value: number, most: number) => Math.max(-most, Math.min(most, value))

/** The logo to play with. The stones fill up with the download, and can be thrown around meanwhile. */
export function Stones({ part }: { part: number }) {
  const id = useId()
  const svg = useRef<SVGSVGElement>(null)
  const shapes = useRef<(SVGPathElement | null)[]>([])
  const bodies = useRef<Body[]>(STONES.map(still))
  const held = useRef<{ stone: number; dx: number; dy: number; at: number } | null>(null)
  const frame = useRef(0)
  const calm = useRef(false)

  useEffect(() => {
    calm.current = window.matchMedia("(prefers-reduced-motion: reduce)").matches
    return () => cancelAnimationFrame(frame.current)
  }, [])

  const point = (event: PointerEvent) => {
    const matrix = svg.current?.getScreenCTM()
    if (!matrix) return null
    return new DOMPoint(event.clientX, event.clientY).matrixTransform(matrix.inverse())
  }

  /** The edges of the window, so nothing flies away for good */
  const walls = () => {
    const matrix = svg.current?.getScreenCTM()?.inverse()
    if (!matrix) return null
    const from = new DOMPoint(0, 0).matrixTransform(matrix)
    const to = new DOMPoint(window.innerWidth, window.innerHeight).matrixTransform(matrix)
    return { left: from.x + RADIUS, top: from.y + RADIUS, right: to.x - RADIUS, bottom: to.y - RADIUS }
  }

  const run = () => {
    if (frame.current) return
    let last = performance.now()
    const edges = walls()
    const step = (now: number) => {
      // After a pause it goes on instead of jumping
      const time = Math.min((now - last) / 1000, 1 / 30)
      last = now
      const all = bodies.current
      let moves = held.current !== null
      all.forEach((body, i) => {
        if (held.current?.stone === i) return
        const brake = calm.current ? 14 : BRAKE
        body.vx += (-PULL * body.x - brake * body.vx) * time
        body.vy += (-PULL * body.y - brake * body.vy) * time
        body.spin += (-PULL * body.turn - brake * body.spin) * time
        body.x += body.vx * time
        body.y += body.vy * time
        body.turn += body.spin * time
        if (!edges) return
        const x = HOMES[i].x + body.x
        const y = HOMES[i].y + body.y
        if ((x < edges.left && body.vx < 0) || (x > edges.right && body.vx > 0)) body.vx *= -0.7
        if ((y < edges.top && body.vy < 0) || (y > edges.bottom && body.vy > 0)) body.vy *= -0.7
      })
      collide(all, held.current?.stone ?? -1)
      all.forEach((body, i) => {
        const { x, y, vx, vy, turn } = body
        const rests = Math.hypot(x, y) < 0.3 && Math.hypot(vx, vy) < 3 && Math.abs(turn) < 0.2
        if (rests && held.current?.stone !== i) Object.assign(body, still())
        else moves = true
        const at = HOMES[i]
        shapes.current[i]?.setAttribute("transform", `translate(${body.x} ${body.y}) rotate(${body.turn} ${at.x} ${at.y})`)
      })
      frame.current = moves ? requestAnimationFrame(step) : 0
    }
    frame.current = requestAnimationFrame(step)
  }

  const grab = (stone: number) => (event: PointerEvent<SVGPathElement>) => {
    const at = point(event)
    if (!at) return
    event.currentTarget.setPointerCapture(event.pointerId)
    const body = bodies.current[stone]
    held.current = { stone, dx: at.x - body.x, dy: at.y - body.y, at: event.timeStamp }
    body.vx = body.vy = body.spin = 0
    run()
  }
  const drag = (event: PointerEvent) => {
    const at = held.current && point(event)
    if (!at || !held.current) return
    const { stone, dx, dy } = held.current
    const body = bodies.current[stone]
    const time = Math.max((event.timeStamp - held.current.at) / 1000, 0.004)
    const [x, y] = [at.x - dx, at.y - dy]
    // The last few moves count, one alone jumps around
    body.vx = within(body.vx * 0.5 + ((x - body.x) / time) * 0.5, FASTEST)
    body.vy = within(body.vy * 0.5 + ((y - body.y) / time) * 0.5, FASTEST)
    body.x = x
    body.y = y
    held.current.at = event.timeStamp
  }
  const drop = (event: PointerEvent) => {
    if (!held.current) return
    const body = bodies.current[held.current.stone]
    // Whoever holds it still first does not throw it
    if (event.timeStamp - held.current.at > 90) body.vx = body.vy = 0
    body.spin = calm.current ? 0 : body.vx * 0.25
    held.current = null
  }
  const burst = () => {
    if (calm.current) return
    bodies.current.forEach((body, i) => {
      body.vx += STONES[i].x * BURST
      body.vy += STONES[i].y * BURST
      body.spin += (i % 2 ? 1 : -1) * 260
    })
    run()
  }

  return (
    <svg ref={svg} className="stones" viewBox="34 34 444 444" role="group" aria-label="The logo to play with">
      <defs>
        {STONES.map((_, i) => {
          const full = Math.max(0, Math.min(1, part * STONES.length - i))
          // The line around a stone reaches a little further than the stone
          return (
            <linearGradient key={i} id={`${id}${i}`} x1="0" y1="1.12" x2="0" y2="-0.12">
              <stop offset={full} className="stone-full" />
              <stop offset={full} className="stone-empty" />
            </linearGradient>
          )
        })}
      </defs>
      {STONES.map(({ path }, i) => (
        <path
          key={i}
          ref={(shape) => {
            shapes.current[i] = shape
          }}
          className="stone"
          d={path}
          fill={`url(#${id}${i})`}
          stroke={`url(#${id}${i})`}
          strokeWidth={26}
          onPointerDown={grab(i)}
          onPointerMove={drag}
          onPointerUp={drop}
          onPointerCancel={drop}
        />
      ))}
      <g
        className="stones-middle"
        role="button"
        tabIndex={0}
        aria-label="Push the stones away"
        onClick={burst}
        onKeyDown={(event) => {
          if (event.key !== "Enter" && event.key !== " ") return
          event.preventDefault()
          burst()
        }}
      >
        <path d={MIDDLE} />
        <text x={CENTER} y={CENTER + 4} textAnchor="middle" dominantBaseline="middle">
          {Math.floor(part * 100)}%
        </text>
      </g>
    </svg>
  )
}

/** Stones push each other away, and the middle one stays where it is. */
function collide(all: Body[], held: number) {
  const place = (i: number) => ({ x: HOMES[i].x + all[i].x, y: HOMES[i].y + all[i].y })
  const moved = (i: number) => i === held || Math.hypot(all[i].x, all[i].y) > 1
  const part = (i: number, x: number, y: number, by: number) => {
    if (i === held) return
    all[i].x += x * by
    all[i].y += y * by
  }
  for (let i = 0; i < all.length; i++) {
    for (let j = i + 1; j < all.length; j++) {
      if (!moved(i) && !moved(j)) continue
      const [a, b] = [place(i), place(j)]
      const far = Math.hypot(b.x - a.x, b.y - a.y) || 1
      const deep = RADIUS * 1.85 - far
      if (deep <= 0) continue
      const [x, y] = [(b.x - a.x) / far, (b.y - a.y) / far]
      part(i, x, y, -deep / 2)
      part(j, x, y, deep / 2)
      const speed = (all[i].vx - all[j].vx) * x + (all[i].vy - all[j].vy) * y
      if (speed <= 0) continue
      const push = speed * 0.9
      if (i !== held) Object.assign(all[i], { vx: all[i].vx - x * push, vy: all[i].vy - y * push })
      if (j !== held) Object.assign(all[j], { vx: all[j].vx + x * push, vy: all[j].vy + y * push })
    }
    const at = place(i)
    const far = Math.hypot(at.x - CENTER, at.y - CENTER) || 1
    const deep = MIDDLE_RADIUS + RADIUS - 8 - far
    if (deep <= 0 || !moved(i)) continue
    const [x, y] = [(at.x - CENTER) / far, (at.y - CENTER) / far]
    part(i, x, y, deep)
    const speed = all[i].vx * x + all[i].vy * y
    if (speed < 0 && i !== held) Object.assign(all[i], { vx: all[i].vx - x * speed * 1.7, vy: all[i].vy - y * speed * 1.7 })
  }
}

const CHATS = [
  { from: "Tara", text: "hey how much is the rent again?", reply: "It's Rs 84,500, due by the 5th.", file: "Rent_Agreement.pdf" },
  { from: "Arvind Rao", text: "Did we ever pay Kaveri Traders for the shelves?", reply: "Yes, Rs 32,000 on 14 March.", file: "Payments.xlsx" },
  { from: "Meera Pillai", text: "what time do we land on friday", reply: "At 18:40, terminal 2.", file: "Flight_ticket.pdf" },
  { from: "Dev", text: "wifi password at the office pls", reply: "It's falcon-guest, on the welcome sheet.", file: "Welcome.docx" },
  { from: "Sana", text: "Until when can I return the monitor?", reply: "Until 28 January, with the receipt.", file: "Invoice_2291.pdf" },
]
const LETTER = 22

/** Teaches the key with messages that are made up, before the AI is there. */
export function Practice() {
  const [count, setCount] = useState(0)
  const [shown, setShown] = useState(0)
  const [isWriting, setIsWriting] = useState(false)
  const chat = CHATS[count % CHATS.length]
  const isDone = shown >= chat.reply.length
  const press = useRef(() => {})
  press.current = () => {
    if (isWriting && !isDone) return
    if (isDone) {
      setCount(count + 1)
      setShown(0)
      setIsWriting(false)
    } else {
      setIsWriting(true)
    }
  }

  useEffect(() => {
    if (!isWriting || isDone) return
    const timer = window.setTimeout(() => setShown(shown + 1), LETTER)
    return () => window.clearTimeout(timer)
  }, [isWriting, isDone, shown])

  useEffect(() => {
    let isAlone = false
    const down = (event: KeyboardEvent) => {
      isAlone = event.code === "AltLeft" && !event.ctrlKey && !event.shiftKey && !event.metaKey && (isAlone || !event.repeat)
      if (isAlone) event.preventDefault()
    }
    const up = (event: KeyboardEvent) => {
      if (event.code !== "AltLeft" || !isAlone) return
      isAlone = false
      event.preventDefault()
      press.current()
    }
    window.addEventListener("keydown", down)
    window.addEventListener("keyup", up)
    return () => {
      window.removeEventListener("keydown", down)
      window.removeEventListener("keyup", up)
    }
  }, [])

  return (
    <div className="practice">
      <div className="practice-chat" key={count} aria-live="polite">
        <p className="lesson-from">{chat.from}</p>
        <p className="lesson-message">{chat.text}</p>
        {isWriting && <p className="example-reply">{isDone ? chat.reply : chat.reply.slice(0, shown) || " "}</p>}
        {isDone && <p className="small practice-file">From {chat.file}</p>}
      </div>
      <button className="practice-key" onClick={() => press.current()} disabled={isWriting && !isDone}>
        <kbd>{KEY}</kbd>
        <span>{isDone ? "Tap left " + KEY + " for the next one" : "Tap left " + KEY + " to reply"}</span>
      </button>
    </div>
  )
}
