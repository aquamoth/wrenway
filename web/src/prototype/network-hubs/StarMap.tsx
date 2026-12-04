// PROTOTYPE (#161), throwaway: the star-of-hubs map, filling the space it is given. The selected hub
// sits in the centre of the screen at full size; what is further away is drawn closer in and smaller
// (layout.ts, `lens`). Dragging moves the focus with the finger, and on letting go the hub nearest the
// centre becomes the selected one and slides into the centre. A tap on a hub selects it; a tap on the
// selected hub, or on a device, opens its sheet. Pinching (or Ctrl and the wheel, or a trackpad's
// pinch) zooms; the wheel alone pans.
import { useEffect, useMemo, useRef, useState } from 'react'
import { isHub, type Attach, type Item } from './data'
import { ATTENTION, cableWidth, DeviceArt, FoldButton, HubArt, HubLabel, InternetArt, SignalBadge, SpeedBadge } from './art'
import { layout, lens, shapeOf, type Placed, type Pt } from './layout'

/** How the Scan step marks an item: greyed, with a word on why; or trusted. */
export type Mark = { dim?: boolean; caption?: string; trusted?: boolean }

export type StarMapProps = {
  root: Item
  folded: ReadonlySet<string>
  onFold: (id: string) => void
  onOpen: (item: Item, parent?: Item, attach?: Attach) => void
  initial?: string
  mark?: (item: Item) => Mark | undefined
  /** A tap on any hub opens its sheet, as well as selecting it. */
  tapOpens?: boolean
}

const ease = (k: number) => 1 - (1 - k) ** 3

export function StarMap({ root, folded, onFold, onOpen, initial, mark, tapOpens }: StarMapProps) {
  const box = useRef<HTMLDivElement>(null)
  const size = useSize(box)
  // On a wide screen the router's biggest spoke runs sideways, on a tall one down, and things are drawn a little larger.
  const wide = size.w > size.h * 1.15
  const base = size.w >= 900 ? 1.2 : 1
  const target = useMemo(() => layout(root, folded, wide ? 0 : Math.PI / 2), [root, folded, wide])
  const pos = useTweened(target)

  // The camera: the selected hub, how far the view is off it, and the zoom.
  const [anchor, setAnchor] = useState(initial ?? root.id)
  const [offset, setOffset] = useState<Pt>({ x: 0, y: 0 })
  const [zoom, setZoom] = useState(1)
  const shownAnchor = pos.has(anchor) ? anchor : nearestShownAncestor(anchor, target) ?? root.id
  const at = pos.get(shownAnchor) ?? { x: 0, y: 0 }
  const centre = { x: at.x + offset.x, y: at.y + offset.y }
  const view = { w: size.w, h: size.h, centre, zoom: zoom * base }

  // The latest of everything, for the handlers that live across renders.
  const live = useRef({ centre, zoom, base, pos, target })
  live.current = { centre, zoom, base, pos, target }

  const glide = useRef(0)
  const settle = (from: Pt) => {
    cancelAnimationFrame(glide.current)
    const start = performance.now()
    const tick = (t: number) => {
      const k = ease(Math.min(1, (t - start) / 360))
      setOffset({ x: from.x * (1 - k), y: from.y * (1 - k) })
      if (k < 1) glide.current = requestAnimationFrame(tick)
    }
    glide.current = requestAnimationFrame(tick)
  }
  /** Selects a hub and slides it into the centre, from wherever the view is now. */
  const go = (id: string) => {
    const p = live.current.pos.get(id)
    if (!p) return
    const c = live.current.centre
    setAnchor(id)
    const from = { x: c.x - p.x, y: c.y - p.y }
    setOffset(from)
    settle(from)
  }
  /** After a drag: the hub nearest the centre becomes the selected one. */
  const snap = () => {
    const c = live.current.centre
    let best = root.id
    let bestD = Infinity
    for (const [id, p] of live.current.pos) {
      const placed = live.current.target.get(id)
      if (!placed || !isHub(placed.item)) continue
      const d = Math.hypot(p.x - c.x, p.y - c.y)
      if (d < bestD) [best, bestD] = [id, d]
    }
    go(best)
  }
  const snapRef = useRef(snap)
  snapRef.current = snap

  // Dragging and pinching.
  const pointers = useRef(new Map<number, Pt>())
  const gesture = useRef<{ x: number; y: number; c: Pt; d?: number; z: number } | null>(null)
  const dragged = useRef(false)
  const begin = () => {
    cancelAnimationFrame(glide.current)
    const ps = [...pointers.current.values()]
    const mid = { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length }
    const d = ps.length > 1 ? Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) : undefined
    const a = live.current.pos.get(shownAnchor) ?? { x: 0, y: 0 }
    gesture.current = { ...mid, c: { x: live.current.centre.x - a.x, y: live.current.centre.y - a.y }, d, z: live.current.zoom }
  }
  const onPointerDown = (e: React.PointerEvent) => {
    pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY })
    if (pointers.current.size === 1) dragged.current = false
    begin()
  }
  const onPointerMove = (e: React.PointerEvent) => {
    if (!pointers.current.has(e.pointerId) || !gesture.current) return
    pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY })
    const g = gesture.current
    const ps = [...pointers.current.values()]
    const mid = { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length }
    const dx = mid.x - g.x
    const dy = mid.y - g.y
    if (Math.hypot(dx, dy) > 6) dragged.current = true
    let z = g.z
    if (g.d && ps.length > 1) {
      z = clampZoom(g.z * (Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) / g.d))
      dragged.current = true
      setZoom(z)
    }
    if (dragged.current) setOffset({ x: g.c.x - dx / (z * live.current.base), y: g.c.y - dy / (z * live.current.base) })
  }
  const onPointerUp = (e: React.PointerEvent) => {
    if (!pointers.current.delete(e.pointerId)) return
    if (pointers.current.size > 0) return begin()
    gesture.current = null
    if (dragged.current) snap()
  }

  // The wheel: pans, or zooms with Ctrl (a trackpad's pinch), and settles on a hub once it stops.
  useEffect(() => {
    const el = box.current
    if (!el) return
    let idle = 0
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      cancelAnimationFrame(glide.current)
      if (e.ctrlKey) setZoom((z) => clampZoom(z * Math.exp(-e.deltaY * 0.01)))
      else {
        const z = live.current.zoom * live.current.base
        setOffset((o) => ({ x: o.x + e.deltaX / z, y: o.y + e.deltaY / z }))
      }
      clearTimeout(idle)
      idle = window.setTimeout(() => snapRef.current(), 260)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => {
      el.removeEventListener('wheel', onWheel)
      clearTimeout(idle)
    }
  }, [])

  const tap = (fn: () => void) => () => {
    if (!dragged.current) fn()
  }

  const placedList = [...target.values()].filter((p) => pos.has(p.item.id))
  const at2 = (p: Placed) => pos.get(p.item.id) ?? p
  const screen = (p: Pt) => lens(view, p)
  /** A port's point on screen, or the item's centre. */
  const portAt = (p: Placed, port: number | undefined) => {
    const c = at2(p)
    const s = screen(c)
    const off = port !== undefined ? shapeOf(p.item).ports.get(port) : undefined
    return off ? { x: s.x + off.x * s.scale, y: s.y + off.y * s.scale, scale: s.scale } : s
  }

  const internetPlaced = target.get('internet')
  const internet = internetPlaced ? screen(at2(internetPlaced)) : undefined

  const lines = placedList.flatMap((p) => {
    if (!p.parent || !p.attach) return []
    const parent = target.get(p.parent.id)
    if (!parent) return []
    const a = p.attach
    const from = portAt(parent, a.port)
    const to = portAt(p, a.uplink)
    const k = (from.scale + to.scale) / 2
    const m = mark?.(p.item)
    const offline = p.item.kind === 'device' && p.item.online === false
    const stroke = a.anomaly ? ATTENTION : p.item.kind === 'internet' ? '#3b82f6' : a.wifi ? '#38bdf8' : '#94a3b8'
    return [{ id: p.item.id, from, to, k, stroke, width: Math.max(1, cableWidth(a) * k), opacity: m?.dim ? 0.35 : offline ? 0.45 : 1, a, scale: to.scale, clear: (Math.hypot(shapeOf(parent.item).w, shapeOf(parent.item).h) / 2) * from.scale + 4 }]
  })

  return (
    <div
      ref={box}
      className="relative h-full w-full touch-none overflow-hidden select-none"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
    >
      {size.w > 0 && (
        <svg width={size.w} height={size.h} className="absolute inset-0" role="img" aria-label="Network map">
          {lines.map((l) => (
            <line key={l.id} x1={l.from.x} y1={l.from.y} x2={l.to.x} y2={l.to.y} stroke={l.stroke} strokeWidth={l.width} strokeLinecap="round" opacity={l.opacity} />
          ))}
          {lines.map((l) => {
            const showSignal = l.a.wifi && l.a.signal !== undefined
            const showSpeed = !!l.a.anomaly && l.a.expected !== undefined && l.a.speed !== undefined
            const len = Math.hypot(l.to.x - l.from.x, l.to.y - l.from.y) || 1
            if ((!showSignal && !showSpeed) || l.scale < 0.55) return null
            // A signal, or a slow speed, on its line just clear of the device's icon, name and pill;
            // left out where the line is too short to carry it clear of the hub too.
            const k = Math.min(1, l.k)
            const ux = (l.from.x - l.to.x) / len
            const uy = (l.from.y - l.to.y) / len
            const halfW = showSignal ? 28 : 20
            const reach = Math.min(Math.abs(ux) > 0.01 ? (40 + halfW + 2) / Math.abs(ux) : Infinity, uy > 0.01 ? 68 / uy : uy < -0.01 ? 31 / -uy : Infinity) * k
            if (reach + l.clear + 20 * k > len) return null
            const t = 1 - reach / len
            const x = l.from.x + (l.to.x - l.from.x) * t
            const y = l.from.y + (l.to.y - l.from.y) * t
            return (
              <g key={`b-${l.id}`} transform={`translate(${x},${y}) scale(${Math.min(1, l.k)})`}>
                {showSignal ? <SignalBadge dbm={l.a.signal!} /> : <SpeedBadge mbit={l.a.speed!} />}
              </g>
            )
          })}
          {internet && (
            <g transform={`translate(${internet.x},${internet.y}) scale(${internet.scale})`}>
              <InternetArt labels={internet.scale > 0.45} />
            </g>
          )}
          {placedList
            .filter((p) => p.item.kind === 'device')
            .map((p) => {
              const s = screen(at2(p))
              return (
                <g key={p.item.id} data-id={p.item.id} transform={`translate(${s.x},${s.y}) scale(${s.scale})`} onClick={tap(() => onOpen(p.item, p.parent, p.attach))} style={{ cursor: 'pointer' }}>
                  <rect x={-40} y={-22} width={80} height={78} fill="transparent" />
                  <DeviceArt item={p.item} labels={s.scale >= 0.5} />
                </g>
              )
            })}
          {placedList
            .filter((p) => isHub(p.item))
            .map((p) => {
              const s = screen(at2(p))
              const selected = p.item.id === shownAnchor
              const m = mark?.(p.item)
              const shape = shapeOf(p.item)
              const labels = selected || s.scale >= 0.42
              return (
                <g
                  key={p.item.id}
                  data-id={p.item.id}
                  transform={`translate(${s.x},${s.y}) scale(${s.scale})`}
                  onClick={tap(() => (selected || tapOpens ? (go(p.item.id), onOpen(p.item, p.parent, p.attach)) : go(p.item.id)))}
                  style={{ cursor: 'pointer' }}
                  opacity={m?.dim ? 0.4 : 1}
                  filter={m?.dim ? 'grayscale(1)' : undefined}
                >
                  <rect x={-shape.w / 2 - 10} y={-shape.h / 2 - 10} width={shape.w + 20} height={shape.h + 36} fill="transparent" />
                  <HubArt item={p.item} uplink={p.attach?.uplink} selected={selected} />
                  {m?.trusted && <TrustedTick x={shape.w / 2} y={-shape.h / 2} />}
                  {labels && <HubLabel item={p.item} caption={m?.caption} />}
                  {labels && p.item.children.length > 0 && !m?.dim && <FoldButton item={p.item} folded={p.folded} onToggle={() => onFold(p.item.id)} />}
                </g>
              )
            })}
        </svg>
      )}
    </div>
  )
}

function TrustedTick({ x, y }: { x: number; y: number }) {
  return (
    <g transform={`translate(${x},${y})`}>
      <circle r={8} fill="#059669" stroke="white" strokeWidth={1.5} />
      <path d="M-3.5,0 L-1,2.8 L3.8,-2.6" fill="none" stroke="white" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
    </g>
  )
}

const clampZoom = (z: number) => Math.min(2.4, Math.max(0.5, z))

function nearestShownAncestor(id: string, target: Map<string, Placed>): string | undefined {
  // A hub folded away under another: the camera stays with the nearest one still drawn.
  for (const p of target.values()) if (containsId(p.item, id) && p.folded) return p.item.id
  return undefined
}

function containsId(item: Item, id: string): boolean {
  return item.children.some((a) => a.item.id === id || containsId(a.item, id))
}

/** The positions, gliding to each new layout instead of jumping: a new item comes out of its parent. */
function useTweened(target: Map<string, Placed>): Map<string, Pt> {
  const [pos, setPos] = useState<Map<string, Pt>>(() => new Map([...target].map(([id, p]) => [id, { x: p.x, y: p.y }])))
  const shown = useRef(pos)
  useEffect(() => {
    const from = shown.current
    const start = performance.now()
    let raf = 0
    const tick = (t: number) => {
      const k = ease(Math.min(1, (t - start) / 300))
      const next = new Map<string, Pt>()
      for (const [id, p] of target) {
        const f = from.get(id) ?? (p.parent && from.get(p.parent.id)) ?? p
        next.set(id, { x: f.x + (p.x - f.x) * k, y: f.y + (p.y - f.y) * k })
      }
      shown.current = next
      setPos(next)
      if (k < 1) raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [target])
  return pos
}

/** The size an element has, followed as it changes. */
function useSize(ref: React.RefObject<HTMLElement | null>): { w: number; h: number } {
  const [size, setSize] = useState({ w: 0, h: 0 })
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const observer = new ResizeObserver(([entry]) => setSize({ w: Math.floor(entry.contentRect.width), h: Math.floor(entry.contentRect.height) }))
    observer.observe(el)
    return () => observer.disconnect()
  }, [ref])
  return size
}
