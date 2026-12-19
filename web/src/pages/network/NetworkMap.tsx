// The network map, filling the room it is given: a star of hubs with a fisheye focus (#169, as the
// #161 prototype settled). Where everything sits is layout.ts's, what is drawn where scene.ts's, how
// each item looks art.tsx's.
//
// The selected hub sits in the centre at full size; what is further out is drawn closer in and
// smaller, so everything fits. Dragging moves the focus with the finger, and on letting go the hub
// nearest the centre becomes the selected one and slides into the centre. A tap on a hub selects it; a
// tap on the selected hub, or on a device, opens its sheet; a switch or an access point apart (one
// nobody trusted yet, or in the Black hole) has nothing on it to look at, so a tap selects it and
// opens its sheet at once. Pinching, or Ctrl and the wheel (a trackpad's pinch too), zooms in fine
// steps scaled by the wheel's own movement; the wheel pans, up and down, and sideways with Shift or a
// trackpad's sideways swipe. There is no folding: with the focus there is nothing to hide. Following
// from a sheet (`focus`) moves the focus to what it names, a device too, as a tap on a hub would.
//
// A switch or an access point that waits for trust (`Node.dim`, #175) is greyed, its line too; one in
// the Black hole is greyed with its group's mark, and so is everything it cuts off, devices too (#180),
// each with its own mark; first boot's map (`tapOpens`, `ticks`) opens a hub's sheet at the first tap, and ticks each one the owner trusted (one reached over Wi-Fi: one reached by cable is trusted from the start, #203).
//
// Each item is a control of its own (a button in the list "Network"): a hub's name says what it is,
// with its group while it is apart; a device's its name and its group. The selected hub is
// `aria-current`. On a laptop the router's biggest spoke runs sideways, on a phone down.
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { DeviceArt, GREYED, HubArt, HubLabel, InternetArt, SignalBadge, SpeedBadge, TrustedTick, type Reach } from './art'
import { layout, type Placed, type Pt } from './layout'
import { elsewhereKey, labelDrop, scene, type BadgeDrawn, type Mark } from './scene'
import { isHub } from './shapes'
import type { Node } from './tree'

export type NetworkMapProps = {
  root: Node
  /** Whether each hub, and the Internet, is reachable. */
  reach: (node: Node) => Reach
  internet: Reach
  /** The quiet mark under an item's name: a device's access group, a group a switch or an access point is apart in. */
  mark: (node: Node) => Mark | undefined
  /** Opens an item's sheet. */
  onOpen: (node: Node) => void
  /** A tap on any hub opens its sheet too, not only on the selected one: first boot's, where each is there to be trusted. */
  tapOpens?: boolean
  /** A green tick on each switch or access point the owner trusted, as first boot shows them. */
  ticks?: boolean
  /** Moves the focus to the item with this key and slides it into the centre; a new object each time, to move it again. */
  focus?: { key: string }
}

const ease = (k: number) => 1 - (1 - k) ** 3
const clampZoom = (z: number) => Math.min(2.4, Math.max(0.5, z))

export function NetworkMap({ root, reach, internet: internetReach, mark, onOpen, focus, tapOpens, ticks }: NetworkMapProps) {
  const box = useRef<HTMLDivElement>(null)
  const size = useSize(box)
  // On a wide screen the router's biggest spoke runs sideways, on a tall one down, and things are drawn a little larger.
  const wide = size.w > size.h * 1.15
  const base = size.w >= 900 ? 1.2 : 1
  const target = useMemo(() => layout(root, wide ? 0 : Math.PI / 2), [root, wide])
  const pos = useTweened(target)

  // The camera: the selected hub, how far the view is off it, and the zoom.
  const [anchor, setAnchor] = useState(root.key)
  const [offset, setOffset] = useState<Pt>({ x: 0, y: 0 })
  const [zoom, setZoom] = useState(1)
  // A hub that left the map (forgotten, or filtered away) takes the focus back to the router.
  const selected = pos.has(anchor) && target.has(anchor) ? anchor : root.key
  const at = pos.get(selected) ?? { x: 0, y: 0 }
  const centre = { x: at.x + offset.x, y: at.y + offset.y }
  const view = { w: size.w, h: size.h, centre, zoom: zoom * base }

  // The latest of everything, for the handlers that live across renders.
  const live = useRef({ centre, zoom, base, pos, target, selected })
  useEffect(() => {
    live.current = { centre, zoom, base, pos, target, selected }
  })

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
  /** Selects a hub (or a device followed to) and slides it into the centre, from wherever the view is now. */
  const go = (key: string) => {
    const p = live.current.pos.get(key)
    if (!p) return
    const c = live.current.centre
    setAnchor(key)
    const from = { x: c.x - p.x, y: c.y - p.y }
    setOffset(from)
    settle(from)
  }
  /** After a drag or the wheel: the hub nearest the centre becomes the selected one. */
  const snap = () => {
    const c = live.current.centre
    let best = live.current.selected
    let bestD = Infinity
    for (const [key, p] of live.current.pos) {
      const placed = live.current.target.get(key)
      if (!placed || !isHub(placed.node)) continue
      const d = Math.hypot(p.x - c.x, p.y - c.y)
      if (d < bestD) [best, bestD] = [key, d]
    }
    go(best)
  }
  const snapRef = useRef(snap)
  const goRef = useRef(go)
  useEffect(() => {
    snapRef.current = snap
    goRef.current = go
  })
  useEffect(() => {
    if (focus) goRef.current(focus.key)
  }, [focus])

  // Dragging and pinching. The pointer is captured only once it drags, so a tap stays a tap on what it is on.
  const pointers = useRef(new Map<number, Pt>())
  const gesture = useRef<{ x: number; y: number; c: Pt; d?: number; z: number } | null>(null)
  const dragged = useRef(false)
  const begin = () => {
    cancelAnimationFrame(glide.current)
    const ps = [...pointers.current.values()]
    const mid = { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length }
    const d = ps.length > 1 ? Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) : undefined
    const a = live.current.pos.get(live.current.selected) ?? { x: 0, y: 0 }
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
    if (!dragged.current && Math.hypot(dx, dy) > 6) {
      dragged.current = true
      box.current?.setPointerCapture(e.pointerId)
    }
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
    if (dragged.current) snapRef.current()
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

  /** A tap, but not the end of a drag. */
  const tap = (fn: () => void) => () => {
    if (!dragged.current) fn()
  }
  const onHub = (p: Placed) => {
    if (p.node.key === selected || p.node.apart || tapOpens) onOpen(p.node)
    go(p.node.key)
  }

  const s = size.w > 0 ? scene({ placed: target, at: pos, view, selected, mark }) : undefined
  const name = (node: Node) => [node.name, node.kind === 'device' || node.apart ? mark(node)?.text : undefined].filter(Boolean).join(' ')

  return (
    <div
      ref={box}
      className="absolute inset-0 touch-none overflow-hidden select-none"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
    >
      {s && (
        <svg width={size.w} height={size.h} className="absolute inset-0">
          <g aria-hidden="true">
            {s.lines.map((l) => (
              <line key={l.key} x1={l.from.x} y1={l.from.y} x2={l.to.x} y2={l.to.y} stroke={l.stroke} strokeWidth={l.width} strokeLinecap="round" strokeDasharray={l.attach.unknown ? `${3 * l.k} ${6 * l.k}` : undefined} opacity={l.opacity} style={l.greyed ? GREYED : undefined} />
            ))}
          </g>
          <g role="list" aria-label="Network">
            {s.internet && (
              <g role="listitem" transform={`translate(${s.internet.at.x},${s.internet.at.y}) scale(${s.internet.at.scale})`}>
                <InternetArt labels={s.internet.labels} reach={internetReach} />
              </g>
            )}
            {s.devices.map(({ placed: p, at: d, labels }) => (
              <g key={p.node.key} role="listitem">
                <Control label={name(p.node)} onActivate={tap(() => onOpen(p.node))} transform={`translate(${d.x},${d.y}) scale(${d.scale})`}>
                  <rect x={-40} y={-22} width={80} height={labels ? 78 : 44} fill="transparent" />
                  {/* Cut off by the Black hole: greyed, with its own group's mark (#180). */}
                  <g style={p.node.dim ? GREYED : undefined}>
                    <DeviceArt node={p.node} labels={labels} mark={mark(p.node)} />
                  </g>
                </Control>
                <Badge badge={s.badges.get(p.node.key)} />
                {p.node.elsewhere?.map((e) => <Badge key={e.parent.key} badge={s.badges.get(elsewhereKey(p.node, e.parent))} />)}
              </g>
            ))}
            {s.hubs.map(({ placed: p, at: h, shape, ifaces, selected: isSelected, labels }) => (
              <g key={p.node.key} role="listitem">
                <Badge badge={s.badges.get(p.node.key)} />
                <Control label={name(p.node)} current={isSelected} onActivate={tap(() => onHub(p))} transform={`translate(${h.x},${h.y}) scale(${h.scale})`}>
                  <rect x={-shape.w / 2 - 10} y={-shape.h / 2 - 10} width={shape.w + 20} height={labelDrop(shape) + shape.h / 2 + (labels ? 36 : 10)} fill="transparent" />
                  {/* Waiting for trust: greyed, disc, interfaces and name, with no mark (#175); in the Black hole, greyed with its mark (#180). */}
                  <g style={p.node.dim ? GREYED : undefined}>
                    <HubArt node={p.node} shape={shape} selected={isSelected} ifaces={ifaces} />
                    {labels && <HubLabel node={p.node} shape={shape} reach={reach(p.node)} mark={p.node.apart === 'black_hole' || (p.node.apart && !p.node.dim) ? mark(p.node) : undefined} />}
                  </g>
                  {ticks && p.node.trusted && !p.node.dim && <TrustedTick shape={shape} />}
                </Control>
              </g>
            ))}
          </g>
        </svg>
      )}
    </div>
  )
}

/** An item as a control: a tap, Enter or Space activates it. */
function Control({ label, current, onActivate, transform, children }: { label: string; current?: boolean; onActivate: () => void; transform: string; children: ReactNode }) {
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== 'Enter' && e.key !== ' ') return
    e.preventDefault()
    onActivate()
  }
  return (
    <g role="button" tabIndex={0} aria-label={label} aria-current={current ? 'true' : undefined} transform={transform} onClick={onActivate} onKeyDown={onKeyDown} className="cursor-pointer outline-none focus-visible:[&>rect:first-child]:stroke-blue-600">
      {children}
    </g>
  )
}

function Badge({ badge }: { badge?: BadgeDrawn }) {
  if (!badge) return null
  return (
    <g transform={`translate(${badge.x},${badge.y}) scale(${badge.k})`} pointerEvents="none">
      {badge.unknown ? (
        <g role="img" aria-label="Connection unknown">
          <circle r={9} fill="white" stroke="#94a3b8" />
          <text y={4} textAnchor="middle" fontSize={12} fontWeight={700} fill="#475569">?</text>
        </g>
      ) : badge.signal !== undefined ? <SignalBadge dbm={badge.signal} /> : <SpeedBadge mbps={badge.speed!} />}
    </g>
  )
}

/** The positions, gliding to each new layout instead of jumping: a new item comes out of its parent. */
function useTweened(target: Map<string, Placed>): Map<string, Pt> {
  const [pos, setPos] = useState<Map<string, Pt>>(() => new Map([...target].map(([key, p]) => [key, { x: p.x, y: p.y }])))
  const shown = useRef(pos)
  useEffect(() => {
    const from = shown.current
    const start = performance.now()
    let raf = 0
    const tick = (t: number) => {
      const k = ease(Math.min(1, (t - start) / 300))
      const next = new Map<string, Pt>()
      for (const [key, p] of target) {
        const f = from.get(key) ?? (p.parent && from.get(p.parent.key)) ?? p
        next.set(key, { x: f.x + (p.x - f.x) * k, y: f.y + (p.y - f.y) * k })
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
