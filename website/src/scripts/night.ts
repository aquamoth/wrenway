// Draws the night on its canvas as the reader scrolls: the frame that belongs to where they are,
// blended with the next one, following the scroll with a little weight.
export {}

interface Hour {
  at: number
  run: number
  time: string
}

const section = document.querySelector<HTMLElement>('[data-night]')
const canvas = section?.querySelector<HTMLCanvasElement>('[data-canvas]')
const context = canvas?.getContext('2d', { alpha: false })
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches
const saving = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData

if (section && canvas && context && !calm && !saving) begin(section, canvas, context)

function begin(section: HTMLElement, canvas: HTMLCanvasElement, context: CanvasRenderingContext2D) {
  const plan = JSON.parse(section.dataset.plan ?? '[]') as Hour[]
  const last = Number(section.dataset.frames) - 1
  const items = [...section.querySelectorAll<HTMLElement>('[data-hour]')]
  const words = items.map((i) => i.querySelector<HTMLElement>('[data-words]'))
  const clock = section.querySelector<HTMLElement>('[data-clock]')
  const bar = section.querySelector<HTMLElement>('[data-bar]')
  const morning = section.querySelector<HTMLElement>('[data-morning]')
  section.toggleAttribute('data-live', true)

  // Every other frame is a picture of its own; the ones between are blends.
  const STEP = 2
  const count = Math.ceil(last / STEP)
  const narrow = matchMedia('(max-width: 767px)')
  let pictures: (HTMLImageElement | undefined)[] = []
  let ready: boolean[] = []

  // Coarse first, then finer, so that any place in the story has something to show early.
  function load() {
    pictures = []
    ready = []
    const mine = pictures
    const shape = narrow.matches ? 'tall' : 'wide'
    const order: number[] = []
    for (const stride of [16, 8, 4, 2, 1]) for (let i = 0; i <= count; i += stride) if (!order.includes(i)) order.push(i)
    let at = 0
    const next = () => {
      const i = order[at++]
      if (i === undefined || mine !== pictures) return
      const img = new Image()
      img.decoding = 'async'
      img.src = `${section.dataset.src}/${shape}/${String(Math.min(i * STEP, last)).padStart(4, '0')}.webp`
      mine[i] = img
      img.onload = () => {
        if (mine === pictures) {
          ready[i] = true
          drawn = -1
          wake()
        }
        next()
      }
      img.onerror = next
    }
    for (let i = 0; i < 8; i++) next()
  }

  /** The nearest picture that has arrived. */
  function nearest(i: number): HTMLImageElement | undefined {
    for (let d = 0; d <= count; d++) {
      if (ready[i - d]) return pictures[i - d]
      if (ready[i + d]) return pictures[i + d]
    }
    return undefined
  }

  function fit() {
    const scale = Math.min(devicePixelRatio, 2)
    const { width, height } = canvas.getBoundingClientRect()
    canvas.width = Math.round(width * scale)
    canvas.height = Math.round(height * scale)
    drawn = -1
    wake()
  }

  function paint(img: HTMLImageElement, alpha: number) {
    const { width: w, height: h } = canvas
    // Wide: fill the screen. Tall: the picture's full width at the top, the words below it.
    const scale = narrow.matches ? Math.max(w / img.naturalWidth, (h * 0.72) / img.naturalHeight) : Math.max(w / img.naturalWidth, h / img.naturalHeight)
    const iw = img.naturalWidth * scale
    const ih = img.naturalHeight * scale
    context.globalAlpha = alpha
    context.drawImage(img, (w - iw) * (narrow.matches ? 0.5 : 0.62), narrow.matches ? 0 : (h - ih) / 2, iw, ih)
    context.globalAlpha = 1
  }

  function draw(frame: number) {
    const exact = Math.min(frame / STEP, count)
    const i = Math.floor(exact)
    const base = ready[i] ? pictures[i] : nearest(i)
    if (!base) return
    if (narrow.matches) {
      context.fillStyle = '#120e26'
      context.fillRect(0, 0, canvas.width, canvas.height)
    }
    paint(base, 1)
    const after = pictures[i + 1]
    if (ready[i] && ready[i + 1] && after && exact - i > 0.02) paint(after, exact - i)
    // The next few in both directions are decoded before they are needed.
    for (const d of [2, 3, 4, -1, -2]) if (ready[i + d]) void pictures[i + d]?.decode().catch(() => {})
  }

  const minutes = plan.map((h) => {
    const [hh = 0, mm = 0] = h.time.split(':').map(Number)
    // From midnight on it is the next day.
    return (hh < 12 ? hh + 24 : hh) * 60 + mm
  })

  // Where each hour's words stand in the middle of the screen, in page pixels.
  let centers: number[] = []
  function measure() {
    centers = items.map((i) => {
      const box = i.getBoundingClientRect()
      return box.top + scrollY + box.height / 2 - innerHeight / 2
    })
  }

  let current = 0
  let drawn = -1
  let running = false

  function target(): number {
    const y = scrollY
    const first = centers[0] ?? 0
    if (y <= first) return 0
    for (let i = 0; i < centers.length - 1; i++) {
      const a = centers[i] ?? 0
      const b = centers[i + 1] ?? a + 1
      if (y < b) return i + (y - a) / (b - a)
    }
    return centers.length - 1 + Math.min(1, (y - (centers.at(-1) ?? 0)) / innerHeight)
  }

  /** The house rests a little while the words are read, and moves between them. */
  const rest = (t: number) => {
    const s = Math.min(1, Math.max(0, (t - 0.12) / 0.76))
    return s * s * (3 - 2 * s) * 0.55 + s * 0.45
  }

  function show(place: number) {
    const i = Math.min(Math.floor(place), plan.length - 1)
    const t = place - i
    const here = plan[i]
    if (!here) return
    const next = plan[i + 1]
    const frame = next ? here.at + (next.at - here.at) * rest(t) : here.at + (last - here.at) * t
    if (Math.abs(frame - drawn) > 0.04) {
      draw(frame)
      drawn = frame
    }
    const from = minutes[i] ?? 0
    const now = Math.round(from + ((minutes[i + 1] ?? from) - from) * rest(t)) % 1440
    if (clock) clock.textContent = `${String(Math.floor(now / 60)).padStart(2, '0')}:${String(now % 60).padStart(2, '0')}`
    if (bar) bar.style.transform = `scaleX(${Math.min(1, place / (plan.length - 1))})`
    if (morning) morning.style.opacity = String(Math.max(0, Math.min(1, (place - plan.length + 1.75) / 0.7)))
    words.forEach((w, n) => {
      if (!w) return
      const away = Math.abs(place - n) * (place < n ? (plan[n - 1]?.run ?? 1) : (plan[n]?.run ?? 1))
      const seen = Math.max(0, Math.min(1, 1.55 - away * 2.9))
      w.style.opacity = String(seen)
      w.style.visibility = seen === 0 ? 'hidden' : 'visible'
    })
  }

  function tick() {
    const goal = target()
    current += (goal - current) * 0.16
    if (Math.abs(goal - current) < 0.0004) current = goal
    show(current)
    if (current !== goal) requestAnimationFrame(tick)
    else running = false
  }
  function wake() {
    if (running) return
    running = true
    requestAnimationFrame(tick)
  }

  // Nothing is fetched until the reader has begun to scroll and the story is near: on a phone it is
  // near from the start, and its pictures are far heavier than all the rest.
  let begun = false
  const near = new IntersectionObserver(
    (entries, me) => {
      if (!entries.some((e) => e.isIntersecting) || begun) return
      begun = true
      me.disconnect()
      load()
    },
    { rootMargin: '120% 0px' },
  )
  if (scrollY > 0) near.observe(section)
  else addEventListener('scroll', () => near.observe(section), { once: true, passive: true })

  addEventListener('scroll', wake, { passive: true })
  new ResizeObserver(() => {
    measure()
    fit()
  }).observe(section)
  narrow.addEventListener('change', () => {
    if (begun) load()
    fit()
  })
  measure()
  current = target()
  fit()
}
