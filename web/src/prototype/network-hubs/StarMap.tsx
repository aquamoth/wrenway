// PROTOTYPE (#161), throwaway: the star-of-hubs map, filling the space it is given. The selected hub
// sits in the centre of the screen at full size; what is further away is drawn closer in and smaller
// (layout.ts, `lens`). Dragging moves the focus with the finger, and on letting go the hub nearest the
// centre becomes the selected one and slides into the centre. A tap on a hub selects it; a tap on the
// selected hub, or on a device, opens its sheet. Pinching (or Ctrl and the wheel, or a trackpad's
// pinch) zooms, in fine steps; the wheel pans, up and down, and sideways with Shift or a trackpad.
import { useEffect, useMemo, useRef, useState } from 'react'
import { isHub, type Attach, type Item } from './data'
import { ATTENTION, cableWidth, DeviceArt, deviceBoxes, HubArt, HubLabel, hubLabelBox, InternetArt, labelDrop, SignalBadge, SpeedBadge, type Box, type Iface } from './art'
import { IFACE, layout, lens, shapeOf, type Placed, type Pt } from './layout'

/** How first boot marks an item: greyed, with a word on why; untrusted; or trusted. */
export type Mark = { dim?: boolean; caption?: string; untrusted?: boolean; trusted?: boolean }

export type StarMapProps = {
  root: Item
  onOpen: (item: Item, parent?: Item, attach?: Attach) => void
  initial?: string
  mark?: (item: Item) => Mark | undefined
  /** A tap on any hub opens its sheet, as well as selecting it. */
  tapOpens?: boolean
  /** Moves the focus to this item, as a tap on it would; a new object each time, to move it again. */
  focus?: { id: string }
}

const ease = (k: number) => 1 - (1 - k) ** 3

export function StarMap({ root, onOpen, initial, mark, tapOpens, focus }: StarMapProps) {
  const box = useRef<HTMLDivElement>(null)
  const size = useSize(box)
  // On a wide screen the router's biggest spoke runs sideways, on a tall one down, and things are drawn a little larger.
  const wide = size.w > size.h * 1.15
  const base = size.w >= 900 ? 1.2 : 1
  const target = useMemo(() => layout(root, wide ? 0 : Math.PI / 2), [root, wide])
  const pos = useTweened(target)

  // The camera: the selected hub, how far the view is off it, and the zoom.
  const [anchor, setAnchor] = useState(initial ?? root.id)
  const [offset, setOffset] = useState<Pt>({ x: 0, y: 0 })
  const [zoom, setZoom] = useState(1)
  const shownAnchor = pos.has(anchor) ? anchor : root.id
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
  const goRef = useRef(go)
  goRef.current = go
  useEffect(() => {
    if (focus) goRef.current(focus.id)
  }, [focus])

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
      // Half as quick as the fingers part, for a finer zoom.
      z = clampZoom(g.z * Math.sqrt(Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) / g.d))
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

  // The wheel: pans (up and down; left and right with Shift, or a trackpad's sideways swipe), or
  // zooms with Ctrl (a trackpad's pinch) in steps as fine as the wheel's own: a mouse notch zooms by
  // about a seventh, a trackpad smoothly. It settles on a hub once it stops.
  useEffect(() => {
    const el = box.current
    if (!el) return
    let idle = 0
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      cancelAnimationFrame(glide.current)
      // Lines or pages, as some browsers count a notch, to pixels.
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? el.clientHeight : 1
      const dx = e.deltaX * unit
      const dy = e.deltaY * unit
      if (e.ctrlKey) setZoom((z) => clampZoom(z * Math.exp(-dy * 0.0015)))
      else {
        const z = live.current.zoom * live.current.base
        // Shift turns the wheel sideways, where the browser hasn't already done so.
        const [px, py] = e.shiftKey && dx === 0 ? [dy, 0] : [dx, dy]
        setOffset((o) => ({ x: o.x + px / z, y: o.y + py / z }))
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
  const shapeFor = (p: Placed) => shapeOf(p.item)

  const internetPlaced = target.get('internet')
  const internet = internetPlaced ? screen(at2(internetPlaced)) : undefined

  // Interfaces: each round hub's ports in use, each on the rim in the direction of what it leads to
  // (as the screen draws it), nudged apart where two would overlap.
  const ifaceAngles = new Map<string, Map<number, number>>()
  for (const p of placedList) {
    const r = shapeFor(p).round
    if (r === undefined) continue
    const c = screen(at2(p))
    const towards = (q: Placed | undefined) => {
      if (!q || !pos.has(q.item.id)) return undefined
      const t = screen(at2(q))
      return Math.atan2(t.y - c.y, t.x - c.x)
    }
    const wants: { port: number; angle: number }[] = []
    const want = (port: number | undefined, angle: number | undefined) => port !== undefined && angle !== undefined && wants.push({ port, angle })
    for (const a of p.item.children) want(a.port, towards(target.get(a.item.id)))
    if (p.item.wan !== undefined) want(p.item.wan, towards(internetPlaced))
    if (p.parent) want(p.attach?.uplink, towards(target.get(p.parent.id)))
    ifaceAngles.set(p.item.id, spread(wants, 2 * Math.asin(Math.min(1, (IFACE + 1.5) / r))))
  }

  /** Where a line ends at an item: a hub's interface (or its rim, facing the line), a device's centre. */
  const end = (p: Placed, port: number | undefined, towards: Pt) => {
    const s = screen(at2(p))
    if (!isHub(p.item)) return s
    const shape = shapeFor(p)
    const r = shape.round ?? shape.w / 2
    const a = (port !== undefined ? ifaceAngles.get(p.item.id)?.get(port) : undefined) ?? Math.atan2(towards.y - s.y, towards.x - s.x)
    return { x: s.x + Math.cos(a) * r * s.scale, y: s.y + Math.sin(a) * r * s.scale, scale: s.scale }
  }

  const lines = placedList.flatMap((p) => {
    if (!p.parent || !p.attach) return []
    const parent = target.get(p.parent.id)
    if (!parent) return []
    const a = p.attach
    const from = end(parent, a.port, screen(at2(p)))
    const to = end(p, a.uplink, screen(at2(parent)))
    const k = (from.scale + to.scale) / 2
    const m = mark?.(p.item)
    const offline = p.item.kind === 'device' && p.item.online === false
    const stroke = a.anomaly ? ATTENTION : p.item.kind === 'internet' ? '#3b82f6' : a.wifi ? '#38bdf8' : '#94a3b8'
    return [{ id: p.item.id, from, to, k, stroke, width: Math.max(1, cableWidth(a) * k), opacity: m?.dim ? 0.35 : offline ? 0.45 : 1, a, scale: to.scale }]
  })

  /** A hub's place on screen, and how it is drawn there. */
  const hubs = placedList
    .filter((p) => isHub(p.item))
    .map((p) => {
      const s = screen(at2(p))
      const shape = shapeFor(p)
      const angles = ifaceAngles.get(p.item.id)
      const ifaces: Iface[] = angles && shape.round !== undefined ? [...angles].map(([port, a]) => ({ port, x: Math.cos(a) * shape.round!, y: Math.sin(a) * shape.round! })) : []
      const selected = p.item.id === shownAnchor
      return { p, s, shape, ifaces, selected, labels: selected || s.scale >= 0.42, m: mark?.(p.item) }
    })

  // Everything a badge on a line must keep off, on screen: every icon, disc, name and group mark.
  const keepOff: Obstacle[] = []
  const boxAt = (s: { x: number; y: number; scale: number }, b: Box): Obstacle => ({ x0: s.x + b.x0 * s.scale, x1: s.x + b.x1 * s.scale, y0: s.y + b.y0 * s.scale, y1: s.y + b.y1 * s.scale })
  for (const p of placedList) {
    if (p.item.kind !== 'device') continue
    const s = screen(at2(p))
    for (const b of deviceBoxes(p.item, s.scale >= 0.5)) keepOff.push(boxAt(s, b))
  }
  if (internet) {
    keepOff.push({ cx: internet.x, cy: internet.y, r: 19 * internet.scale })
    if (internet.scale > 0.45) keepOff.push(boxAt(internet, { x0: -30, x1: 30, y0: -38, y1: -22 }))
  }
  for (const { p, s, shape, labels, m } of hubs) {
    keepOff.push({ cx: s.x, cy: s.y, r: ((shape.round ?? shape.w / 2) + IFACE + 2) * s.scale })
    if (labels) keepOff.push(boxAt(s, hubLabelBox(p.item, shape, m?.caption ?? (m?.untrusted ? '❔ Untrusted' : undefined))))
  }
  // Each badge goes on the visible part of its line: from the device outwards, the first place where
  // it covers nothing and nothing covers it; left out where the line has no such place.
  const badges: { id: string; x: number; y: number; k: number; signal?: number; speed?: number }[] = []
  for (const l of lines) {
    const signal = l.a.wifi ? l.a.signal : undefined
    const speed = l.a.anomaly && l.a.expected !== undefined ? l.a.speed : undefined
    if ((signal === undefined && speed === undefined) || l.scale < 0.5) continue
    const k = Math.min(1, l.k)
    const hw = (signal !== undefined ? 25 : 20) * k + 2
    const hh = 9 * k + 2
    const len = Math.hypot(l.from.x - l.to.x, l.from.y - l.to.y)
    const ux = (l.from.x - l.to.x) / (len || 1)
    const uy = (l.from.y - l.to.y) / (len || 1)
    for (let d = 0; d <= len; d += 1.5) {
      const x = l.to.x + ux * d
      const y = l.to.y + uy * d
      const rect = { x0: x - hw, x1: x + hw, y0: y - hh, y1: y + hh }
      if (keepOff.some((o) => overlaps(rect, o))) continue
      badges.push({ id: l.id, x, y, k, signal, speed })
      keepOff.push(rect)
      break
    }
  }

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
          {badges.map((b) => (
            <g key={`b-${b.id}`} transform={`translate(${b.x},${b.y}) scale(${b.k})`}>
              {b.signal !== undefined ? <SignalBadge dbm={b.signal} /> : <SpeedBadge mbit={b.speed!} />}
            </g>
          ))}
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
          {hubs.map(({ p, s, ifaces, selected, m }) => (
            <g key={p.item.id} transform={`translate(${s.x},${s.y}) scale(${s.scale})`} opacity={m?.dim ? 0.4 : 1} filter={m?.dim ? 'grayscale(1)' : undefined} pointerEvents="none">
              <HubArt item={p.item} uplink={p.attach?.uplink} selected={selected} ifaces={ifaces} />
            </g>
          ))}
          {hubs.map(({ p, s, shape, selected, labels, m }) => {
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
                <rect x={-shape.w / 2 - 10} y={-shape.h / 2 - 10} width={shape.w + 20} height={labelDrop(shape) + shape.h / 2 + 36} fill="transparent" />
                {m?.trusted && <TrustedTick x={shape.round !== undefined ? shape.round * 0.72 : shape.w / 2} y={shape.round !== undefined ? -shape.round * 0.72 : -shape.h / 2} />}
                {labels && <HubLabel item={p.item} shape={shape} caption={m?.caption} untrusted={m?.untrusted} />}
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

/** Interface angles nudged apart until no two are closer than `gap`, each moving as little as it can. */
/** Something on screen a badge must not touch: a box, or a disc. */
type Obstacle = { x0: number; x1: number; y0: number; y1: number } | { cx: number; cy: number; r: number }

function overlaps(r: { x0: number; x1: number; y0: number; y1: number }, o: Obstacle): boolean {
  if ('r' in o) {
    const dx = o.cx - Math.max(r.x0, Math.min(o.cx, r.x1))
    const dy = o.cy - Math.max(r.y0, Math.min(o.cy, r.y1))
    return dx * dx + dy * dy < o.r * o.r
  }
  return r.x0 < o.x1 && o.x0 < r.x1 && r.y0 < o.y1 && o.y0 < r.y1
}

function spread(wants: { port: number; angle: number }[], gap: number): Map<number, number> {
  const list = wants.map((w) => ({ ...w })).sort((a, b) => a.angle - b.angle)
  const n = list.length
  const g = Math.min(gap, (2 * Math.PI) / Math.max(1, n))
  for (let k = 0; k < 40 && n > 1; k++) {
    let moved = false
    for (let i = 0; i < n; i++) {
      const a = list[i]
      const b = list[(i + 1) % n]
      const d = b.angle - a.angle + (i === n - 1 ? 2 * Math.PI : 0)
      if (d < g - 1e-6) {
        a.angle -= (g - d) / 2
        b.angle += (g - d) / 2
        moved = true
      }
    }
    if (!moved) break
  }
  return new Map(list.map((w) => [w.port, w.angle]))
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
