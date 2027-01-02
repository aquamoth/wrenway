// The network map, filling the room it is given: a star of hubs with a fisheye focus (#169, as the
// #161 prototype settled). Where everything sits is layout.ts's, what is drawn where scene.ts's, how
// each item looks art.tsx's, and the drawing itself MapDrawing.tsx's.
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
// With the home's floor plans behind it (#419), the items sit where the owner placed them (plans.ts,
// ArrangeMap.tsx), the plans are bent by the focus as the items are (PlanCanvas.tsx), and the map stays
// where it is let go.
//
// Where the plans are on several levels (#519), those of one (`level`) are drawn, and what is on another is faint.
//
// With the fisheye off (`flat`, #477) the map is an ordinary flat one: it opens showing everything, stays
// where it is let go, and zooms about the pointer, or the fingers.
//
// Under the Wi-Fi's coverage (`cover`, #421, Coverage.tsx) the map is flat too, with a heatmap over the plans
// and the places that were measured over the items; while someone measures, a tap is of a point of the map.
// While it follows their phone (#523) the map goes along (`eye`), unless they just moved it themselves.
//
// Each item is a control of its own (a button in the list "Network"): a hub's name says what it is,
// with its group while it is apart; a device's its name and its group. The selected hub is
// `aria-current`. On a laptop the router's biggest spoke runs sideways, on a phone down.
import { useEffect, useImperativeHandle, useMemo, useRef, useState, type ReactNode, type Ref } from 'react'
import type { Reach } from './art'
import type { Heat } from './coverage'
import { fit, layout, lens, spacing, type Placed, type Pt } from './layout'
import { PICKER_ROOM } from './level'
import { MapDrawing } from './MapDrawing'
import { PlanCanvas } from './PlanCanvas'
import { arranged, corners, elsewhere, laid, spots, type FloorPlans } from './plans'
import { scene, type Mark } from './scene'
import { isHub } from './shapes'
import type { Node } from './tree'
import { useSize } from './useSize'
import { cx } from '../../ui/cx'

/** Moves the view, and tells where it is. Its middle is that of what the card at the bottom leaves free. */
export type Eye = {
  /** The point of the map in the middle. */
  middle: () => Pt
  /** Slides this point to the middle, from near by. */
  look: (at: Pt) => void
  /** Keeps this point somewhere in the middle, but not while they move the map, or just did. */
  keep: (at: Pt) => void
  /** Slides back to the whole map. */
  whole: () => void
}

/** The Wi-Fi's coverage over the map (Coverage.tsx). */
export type Cover = {
  /** The heatmap over each plan that has one, by the plan's id. */
  heat: Map<string, Heat>
  /** The key of the hub whose heatmap it is, ringed. */
  chosen?: string
  /** What is drawn over it all; `screen` tells where a point of the map is, `middle` is the eye's. */
  over: (screen: (at: Pt) => Pt, middle: Pt) => ReactNode
  eye?: Ref<Eye>
  /** What is kept free at the bottom as it opens. */
  foot: number
  onHub: (node: Node) => void
  /** A tap anywhere, of a point of the map: the items take none meanwhile. */
  onTap?: (at: Pt) => void
}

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
  /** The home's floor plans, and where the owner placed items on them (#419). */
  floorPlans?: FloorPlans
  /** The level whose plans are drawn. */
  level?: number
  /** Without the fisheye (#477). */
  flat?: boolean
  cover?: Cover
}

const ease = (k: number) => 1 - (1 - k) ** 3
/** How far the map zooms out: as far as names can be read; with floor plans, far enough to see a whole home. */
const OUT = { plain: 0.5, plans: 0.2 }

const clampZoom = (z: number, out: number) => Math.min(2.4, Math.max(out, z))

/** How many times as large as the whole map it is from near by. */
const NEAR = 3
/** How long the map stays where they moved it, in milliseconds. */
const LEFT_ALONE = 5_000
/** How far from the middle what is kept there gets, as a part of the width. */
const ASTRAY = 0.22

/** How long the map takes to slide, in milliseconds. */
const SLIDES = 450

/** Where the view is: how far off the selected hub, on the map, and the zoom. */
type Camera = { offset: Pt; zoom: number }

/** An offset zoomed from `z` to `next` about a point of the screen, `at` from its middle: what is there stays there. */
const about = (offset: Pt, at: Pt, z: number, next: number): Pt => ({ x: offset.x + at.x / z - at.x / next, y: offset.y + at.y / z - at.y / next })

export function NetworkMap({ root, reach, internet: internetReach, mark, onOpen, focus, floorPlans, level = 0, flat = false, tapOpens, ticks, cover }: NetworkMapProps) {
  const box = useRef<HTMLDivElement>(null)
  const size = useSize(box)
  // On a wide screen the router's biggest spoke runs sideways, on a tall one down, and things are drawn a little larger.
  const wide = size.w > size.h * 1.15
  const base = size.w >= 900 ? 1.2 : 1
  // Once the owner arranged the map, it looks the same on every screen.
  const own = floorPlans && arranged(floorPlans) ? floorPlans : undefined
  const down = wide || own ? 0 : Math.PI / 2
  const target = useMemo(() => layout(root, down, own && spots(own)), [root, down, own])
  const plans = useMemo(() => (own ? laid(own) : []), [own])
  const pos = useTweened(target)
  const foot = cover?.foot ?? 0
  // The flat map's view of everything: where it opens, and as far as it zooms out where that is further.
  const whole = useMemo(() => fit([...target.values()], plans.flatMap(corners), size, foot, plans.some((p) => p.level !== plans[0].level) ? PICKER_ROOM : 0), [target, plans, size, foot])
  const shown = useMemo(() => plans.filter((p) => p.level === level), [plans, level])
  const faded = useMemo(() => (own ? elsewhere(own, target, level) : undefined), [own, target, level])
  const apart = useMemo(() => spacing([...target.values()].filter((p) => !faded?.has(p.node.key))), [target, faded])
  const out = Math.min(own ? OUT.plans : OUT.plain, flat ? whole.zoom / base : Infinity)

  // The camera: the selected hub, how far the view is off it, and the zoom; none until it is first moved,
  // and again once the fisheye goes on or off.
  const [anchor, setAnchor] = useState(root.key)
  const [moved, setCamera] = useState<Camera>()
  const [wasFlat, setWasFlat] = useState(flat)
  if (flat !== wasFlat) {
    setWasFlat(flat)
    setCamera(undefined)
  }
  // A hub that left the map (forgotten, or filtered away) takes the focus back to the router.
  const selected = pos.has(anchor) && target.has(anchor) ? anchor : root.key
  const at = pos.get(selected) ?? { x: 0, y: 0 }
  const camera = moved ?? (flat ? { offset: { x: whole.centre.x - at.x, y: whole.centre.y - at.y }, zoom: whole.zoom / base } : { offset: { x: 0, y: 0 }, zoom: 1 })
  const { offset, zoom } = camera
  const centre = { x: at.x + offset.x, y: at.y + offset.y }
  const view = { w: size.w, h: size.h, centre, zoom: zoom * base, flat, spacing: apart }

  // The latest of everything, for the handlers that live across renders.
  const near = clampZoom((NEAR * whole.zoom) / base, out)
  const live = useRef({ centre, camera, base, pos, target, selected, out, flat, whole, near, foot, width: size.w })
  useEffect(() => {
    live.current = { centre, camera, base, pos, target, selected, out, flat, whole, near, foot, width: size.w }
  })

  const glide = useRef(0)
  useEffect(() => () => cancelAnimationFrame(glide.current), [flat])
  const settle = (from: Pt) => {
    cancelAnimationFrame(glide.current)
    const start = performance.now()
    const tick = (t: number) => {
      const k = ease(Math.min(1, (t - start) / 360))
      setCamera((c = live.current.camera) => ({ ...c, offset: { x: from.x * (1 - k), y: from.y * (1 - k) } }))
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
    setCamera({ ...live.current.camera, offset: from })
    settle(from)
  }
  /** After a drag or the wheel: the hub nearest the centre becomes the selected one. A flat map, or one the owner arranged, stays where it is let go, on a room with no hub in it, say. */
  const snap = () => {
    if (own || flat) return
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

  const pointers = useRef(new Map<number, Pt>())
  /** When they last moved the map, and until when it slides by itself. */
  const touched = useRef(-Infinity)
  const sliding = useRef(0)
  useImperativeHandle(cover?.eye, () => {
    /** How far the eye's middle is above the box's, on the map. */
    const lift = (zoom: number) => live.current.foot / 2 / (zoom * live.current.base)
    const middle = () => ({ x: live.current.centre.x, y: live.current.centre.y - lift(live.current.camera.zoom) })
    /** Slides until `centre` is in the box's middle. */
    const slide = (centre: Pt, zoom: number) => {
      cancelAnimationFrame(glide.current)
      const { pos, selected, camera } = live.current
      const anchor = pos.get(selected) ?? { x: 0, y: 0 }
      const offset = { x: centre.x - anchor.x, y: centre.y - anchor.y }
      const start = performance.now()
      sliding.current = start + SLIDES
      const tick = (t: number) => {
        const k = ease(Math.min(1, Math.max(0, t - start) / SLIDES))
        const part = (a: number, b: number) => a + (b - a) * k
        setCamera({ zoom: part(camera.zoom, zoom), offset: { x: part(camera.offset.x, offset.x), y: part(camera.offset.y, offset.y) } })
        if (k < 1) glide.current = requestAnimationFrame(tick)
      }
      glide.current = requestAnimationFrame(tick)
    }
    const to = (at: Pt, zoom: number) => slide({ x: at.x, y: at.y + lift(zoom) }, zoom)
    return {
      middle,
      look: (at) => to(at, Math.max(live.current.camera.zoom, live.current.near)),
      whole: () => slide(live.current.whole.centre, live.current.whole.zoom / live.current.base),
      keep: (at) => {
        const now = performance.now()
        if (pointers.current.size > 0 || now < sliding.current || now - touched.current < LEFT_ALONE) return
        const { camera, base, width } = live.current
        const from = middle()
        if (Math.hypot(at.x - from.x, at.y - from.y) * camera.zoom * base > width * ASTRAY) to(at, camera.zoom)
      },
    }
  }, [])

  /** A point of the page, from the middle of the map's box. */
  const off = (p: Pt): Pt => {
    const { left, top, width, height } = box.current!.getBoundingClientRect()
    return { x: p.x - left - width / 2, y: p.y - top - height / 2 }
  }

  // Dragging and pinching. The pointer is captured only once it drags, so a tap stays a tap on what it is on.
  const gesture = useRef<{ x: number; y: number; c: Pt; d?: number; z: number } | null>(null)
  const dragged = useRef(false)
  const begin = () => {
    cancelAnimationFrame(glide.current)
    const ps = [...pointers.current.values()]
    const mid = { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length }
    const d = ps.length > 1 ? Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) : undefined
    const a = live.current.pos.get(live.current.selected) ?? { x: 0, y: 0 }
    gesture.current = { ...mid, c: { x: live.current.centre.x - a.x, y: live.current.centre.y - a.y }, d, z: live.current.camera.zoom }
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
      z = clampZoom(g.z * Math.sqrt(Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) / g.d), live.current.out)
      dragged.current = true
    }
    if (!dragged.current) return
    touched.current = performance.now()
    const { base, flat } = live.current
    const c = flat ? about(g.c, off(g), g.z * base, z * base) : g.c
    setCamera({ zoom: z, offset: { x: c.x - dx / (z * base), y: c.y - dy / (z * base) } })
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
      touched.current = performance.now()
      // Lines or pages, as some browsers count a notch, to pixels.
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? el.clientHeight : 1
      const dx = e.deltaX * unit
      const dy = e.deltaY * unit
      const { camera, base, out, flat } = live.current
      const pointer = off({ x: e.clientX, y: e.clientY })
      setCamera((c = camera) => {
        if (e.ctrlKey) {
          const zoom = clampZoom(c.zoom * Math.exp(-dy * 0.0015), out)
          return { zoom, offset: flat ? about(c.offset, pointer, c.zoom * base, zoom * base) : c.offset }
        }
        // Shift turns the wheel sideways, where the browser hasn't already done so.
        const [px, py] = e.shiftKey && dx === 0 ? [dy, 0] : [dx, dy]
        return { ...c, offset: { x: c.offset.x + px / (c.zoom * base), y: c.offset.y + py / (c.zoom * base) } }
      })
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
  const tap = (fn: (placed: Placed) => void) => (placed: Placed) => {
    if (!dragged.current) fn(placed)
  }
  const onHub = (p: Placed) => {
    if (cover) return cover.onHub(p.node)
    if (p.node.key === selected || p.node.apart || tapOpens) onOpen(p.node)
    go(p.node.key)
  }

  const s = size.w > 0 ? scene({ placed: target, at: pos, view, selected: cover ? (cover.chosen ?? '') : selected, mark, faded }) : undefined

  const onTap = cover?.onTap
  return (
    <div
      ref={box}
      className={cx('absolute inset-0 touch-none overflow-hidden select-none', onTap && 'cursor-crosshair')}
      onClick={(e) => {
        const p = off({ x: e.clientX, y: e.clientY })
        if (!dragged.current) onTap?.({ x: centre.x + p.x / view.zoom, y: centre.y + p.y / view.zoom })
      }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
    >
      {s && plans.length > 0 && <PlanCanvas plans={shown} view={view} heat={cover?.heat} />}
      {s && (
        <div inert={!!onTap}>
          <MapDrawing scene={s} size={size} mark={mark} reach={reach} internet={internetReach} ticks={ticks} onHub={tap(onHub)} onDevice={tap((p) => onOpen(p.node))} />
        </div>
      )}
      {s && cover?.over((at) => lens(view, at), { x: size.w / 2, y: (size.h - foot) / 2 })}
    </div>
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
