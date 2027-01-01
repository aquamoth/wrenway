// Arranging the network map (#419): the owner adds the home's floor plans, moves, resizes and turns
// them, and drags items to where they are. It all changes a draft (arranging.ts), which the Network tab
// saves at Done or drops at Cancel (NetworkTab.tsx).
//
// The map is flat here, without the focus, so what is dragged stays under the finger. An item is
// dragged as it is. A plan is dragged once a tap picked it, so that dragging one that fills the screen
// moves the map until then; picked, it has a handle on each corner, which resizes it. Two fingers pinch
// and move the map; the wheel moves it, and zooms with Ctrl. The arrow keys move what is picked. The
// view fits everything until the owner first touches it, and again when a plan is added.
//
// One level of the home is arranged at a time (#519): its plans, lined up with a trace of the level nearest
// towards the ground that has any. What is placed on another level is faint and can't be taken hold of; an
// item that isn't placed can be, on any level.
import { useEffect, useRef, useState, type ChangeEvent, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react'
import { api, fileRequest } from '../../api/client'
import { write } from '../../api/write'
import { ConfirmDialog } from '../../ui/ConfirmDialog'
import { cx } from '../../ui/cx'
import { blocked, useSend } from '../../ui/send'
import { Spinner } from '../../ui/Spinner'
import { arrange } from './arranging'
import { SELECTED, type Reach } from './art'
import { fit, layout, lens, type Placed, type Pt } from './layout'
import { PICKER_ROOM } from './level'
import { MapDrawing } from './MapDrawing'
import { PlanCanvas } from './PlanCanvas'
import { addPlan, corners, laid, movePlan, placedElsewhere, put, removePlan, resizePlan, spots, traceOf, turnPlan, unplace, type FloorPlans } from './plans'
import { scene, type Mark } from './scene'
import type { Node } from './tree'
import { useSize } from './useSize'

type Camera = { centre: Pt; zoom: number }
/** What a tap picked, or a pointer has hold of: an item, by its key, or a plan, by its id; a plan's corner to resize it. */
type Thing = { item: string } | { plan: string; corner?: number }

/** What the view keeps free at the bottom, for the buttons. */
const BUTTONS = 72
/** How far an arrow key moves what is picked, on screen; with Shift, for the last bit. */
const STEP = { far: 10, near: 1 }
const ARROWS: Record<string, Pt> = { ArrowLeft: { x: -1, y: 0 }, ArrowRight: { x: 1, y: 0 }, ArrowUp: { x: 0, y: -1 }, ArrowDown: { x: 0, y: 1 } }

const clampZoom = (z: number) => Math.min(4, Math.max(0.02, z))

export function ArrangeMap({ root, draft, level, reach, internet, mark }: {
  root: Node
  /** The arrangement as it is so far. */
  draft: FloorPlans
  /** The level that is arranged. */
  level: number
  reach: (node: Node) => Reach
  internet: Reach
  mark: (node: Node) => Mark | undefined
}) {
  const box = useRef<HTMLDivElement>(null)
  const size = useSize(box)
  const [camera, setCamera] = useState<Camera>()
  const [picked, setPicked] = useState<Thing>()
  const [removing, setRemoving] = useState<string>()

  const [wasOn, setWasOn] = useState(level)
  if (level !== wasOn) {
    setWasOn(level)
    setPicked(undefined)
  }

  const all = laid(draft)
  const plans = all.filter((p) => p.level === level)
  const placed = layout(root, 0, spots(draft))
  const { centre, zoom } = camera ?? fit([...placed.values()], all.flatMap(corners), size, BUTTONS, PICKER_ROOM)
  const view = { ...size, centre, zoom, flat: true }

  const live = useRef({ camera: { centre, zoom }, placed, plans, level })
  useEffect(() => {
    live.current = { camera: { centre, zoom }, placed, plans, level }
  })

  /** Puts a thing at a point of the map; a corner of a plan resizes it. */
  const set = (thing: Thing, to: Pt) =>
    arrange((d) => {
      if (!d) return d
      if ('item' in thing) {
        const node = live.current.placed.get(thing.item)?.node
        return node ? put(d, node, to, live.current.level) : d
      }
      return thing.corner === undefined ? movePlan(d, thing.plan, to) : resizePlan(d, thing.plan, thing.corner, to)
    })
  const whereIs = (thing: Thing): Pt | undefined => {
    if ('item' in thing) return live.current.placed.get(thing.item)
    const plan = live.current.plans.find((p) => p.id === thing.plan)
    return plan && (thing.corner === undefined ? plan : corners(plan)[thing.corner])
  }

  // Dragging and pinching. What the pointer went down on, if it can be dragged, is moved; else the map.
  // The pointer is captured only once it drags, so a tap stays a tap on what it is on.
  const pointers = useRef(new Map<number, Pt>())
  const held = useRef<Thing | undefined>(undefined)
  const gesture = useRef<{ x: number; y: number; camera: Camera; d?: number; thing?: Thing; from?: Pt } | null>(null)
  const dragged = useRef(false)
  const middle = () => {
    const ps = [...pointers.current.values()]
    return { x: ps.reduce((s, p) => s + p.x, 0) / ps.length, y: ps.reduce((s, p) => s + p.y, 0) / ps.length, d: ps.length > 1 ? Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y) : undefined }
  }
  const begin = () => {
    const thing = pointers.current.size === 1 ? held.current : undefined
    gesture.current = { ...middle(), camera: live.current.camera, thing, from: thing && whereIs(thing) }
  }
  const onPointerDown = (e: PointerEvent) => {
    pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY })
    if (pointers.current.size === 1) dragged.current = false
    // A second finger moves the map, whatever the first had hold of.
    else held.current = undefined
    begin()
  }
  const onPointerMove = (e: PointerEvent) => {
    const g = gesture.current
    if (!g || !pointers.current.has(e.pointerId)) return
    pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY })
    const now = middle()
    const [dx, dy] = [now.x - g.x, now.y - g.y]
    if (!dragged.current && (now.d !== undefined || Math.hypot(dx, dy) > 6)) {
      dragged.current = true
      box.current?.setPointerCapture(e.pointerId)
      setCamera(g.camera)
      if (g.thing) setPicked('item' in g.thing ? g.thing : { plan: g.thing.plan })
    }
    if (!dragged.current) return
    if (g.thing) {
      if (g.from) set(g.thing, { x: g.from.x + dx / g.camera.zoom, y: g.from.y + dy / g.camera.zoom })
      return
    }
    // The point of the map between the fingers stays between them.
    const z = g.d && now.d ? clampZoom((g.camera.zoom * now.d) / g.d) : g.camera.zoom
    const { left, top } = box.current!.getBoundingClientRect()
    const under = { x: g.camera.centre.x + (g.x - left - size.w / 2) / g.camera.zoom, y: g.camera.centre.y + (g.y - top - size.h / 2) / g.camera.zoom }
    setCamera({ zoom: z, centre: { x: under.x - (now.x - left - size.w / 2) / z, y: under.y - (now.y - top - size.h / 2) / z } })
  }
  const onPointerUp = (e: PointerEvent) => {
    if (!pointers.current.delete(e.pointerId)) return
    held.current = undefined
    if (pointers.current.size > 0) return begin()
    gesture.current = null
  }

  useEffect(() => {
    const el = box.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? el.clientHeight : 1
      const [dx, dy] = [e.deltaX * unit, e.deltaY * unit]
      const { left, top, width, height } = el.getBoundingClientRect()
      const [x, y] = [e.clientX - left - width / 2, e.clientY - top - height / 2]
      const from = live.current.camera
      setCamera((c = from) => {
        if (e.ctrlKey) {
          const z = clampZoom(c.zoom * Math.exp(-dy * 0.0015))
          return { zoom: z, centre: { x: c.centre.x + x / c.zoom - x / z, y: c.centre.y + y / c.zoom - y / z } }
        }
        const [px, py] = e.shiftKey && dx === 0 ? [dy, 0] : [dx, dy]
        return { ...c, centre: { x: c.centre.x + px / c.zoom, y: c.centre.y + py / c.zoom } }
      })
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [])

  const onKeyDown = (e: KeyboardEvent) => {
    const arrow = ARROWS[e.key]
    const from = picked && whereIs(picked)
    if (!arrow || !from) return
    e.preventDefault()
    setCamera({ centre, zoom })
    const step = (e.shiftKey ? STEP.near : STEP.far) / zoom
    set(picked, { x: from.x + arrow.x * step, y: from.y + arrow.y * step })
  }

  /** A tap, but not the end of a drag. */
  const tap = (fn: () => void) => {
    if (!dragged.current) fn()
  }
  // A phone on the router's USB comes and goes: it has no place of its own.
  const pickItem = (p: Placed) => p.node.kind !== 'phone' && tap(() => setPicked({ item: p.node.key }))
  const pickedPlan = picked && 'plan' in picked ? plans.find((p) => p.id === picked.plan) : undefined
  const pickedItem = picked && 'item' in picked ? picked.item : undefined

  const add = (image: Parameters<typeof addPlan>[2]) => {
    let id = ''
    arrange((d) => {
      if (!d) return d
      for (let n = 1; !id || d.spec.plans.some((p) => p.id === id); n++) id = `plan-${n}`
      return addPlan(d, id, image, level)
    })
    setCamera(undefined)
    setPicked({ plan: id })
  }

  const screen = (p: Pt) => lens(view, p)
  const s = size.w > 0 ? scene({ placed, at: placed, view, selected: pickedItem ?? '', mark, faded: placedElsewhere(draft, level) }) : undefined
  return (
    <>
      <div
        ref={box}
        className="absolute inset-0 touch-none overflow-hidden select-none"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={onKeyDown}
        onClick={(e) => (e.target as Element).tagName === 'svg' && tap(() => setPicked(undefined))}
      >
        {s && <PlanCanvas plans={plans} trace={traceOf(all, level)} view={view} />}
        {s && (
          <MapDrawing
            scene={s}
            size={size}
            mark={mark}
            reach={reach}
            internet={internet}
            onHub={pickItem}
            onDevice={pickItem}
            onGrab={(node) => node.kind !== 'phone' && (held.current = { item: node.key })}
            picked={pickedItem}
            under={
              <g role="list" aria-label="Floor plans">
                {plans.map((plan, i) => (
                  <PlanOutline
                    key={plan.id}
                    label={`Floor plan ${i + 1}`}
                    corners={corners(plan).map(screen)}
                    picked={plan === pickedPlan}
                    onActivate={() => tap(() => setPicked(plan === pickedPlan ? undefined : { plan: plan.id }))}
                    onGrab={(corner) => (held.current = { plan: plan.id, corner })}
                  />
                ))}
              </g>
            }
          />
        )}
      </div>
      <div className="pointer-events-none absolute inset-x-0 bottom-3 flex flex-wrap items-center justify-center gap-2 px-4">
        {pickedPlan && <Tool onClick={() => arrange((d) => d && turnPlan(d, pickedPlan.id))}>Turn</Tool>}
        {pickedPlan && <Tool onClick={() => setRemoving(pickedPlan.id)}>Remove</Tool>}
        {pickedItem && spots(draft).has(pickedItem) && <Tool onClick={() => arrange((d) => d && unplace(d, pickedItem))}>Unplace</Tool>}
        <AddPlan add={add} />
      </div>
      <ConfirmDialog
        open={!!removing}
        title="Remove the floor plan?"
        action="Remove"
        onConfirm={() => {
          arrange((d) => d && removePlan(d, removing!))
          setPicked(undefined)
          setRemoving(undefined)
        }}
        onCancel={() => setRemoving(undefined)}
      >
        What is placed on it goes back to what it is connected to.
      </ConfirmDialog>
    </>
  )
}

/** A plan's outline over its image, as a control: a tap, Enter or Space picks it; picked, it is dragged, and resized by its corners. */
function PlanOutline({ label, corners, picked, onActivate, onGrab }: { label: string; corners: Pt[]; picked: boolean; onActivate: () => void; onGrab: (corner?: number) => void }) {
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== 'Enter' && e.key !== ' ') return
    e.preventDefault()
    onActivate()
  }
  return (
    <g role="listitem">
      <polygon
        role="button"
        tabIndex={0}
        aria-label={label}
        aria-pressed={picked}
        points={corners.map((c) => `${c.x},${c.y}`).join(' ')}
        fill="transparent"
        stroke={picked ? SELECTED : '#94a3b8'}
        strokeWidth={picked ? 2.5 : 1}
        onClick={onActivate}
        onKeyDown={onKeyDown}
        onPointerDown={picked ? () => onGrab() : undefined}
        className={cx('outline-none focus-visible:stroke-blue-600', picked ? 'cursor-move' : 'cursor-pointer')}
      />
      {picked &&
        corners.map((c, i) => (
          <g key={i} data-corner={i} onPointerDown={() => onGrab(i)} className={c.x < corners[(i + 2) % 4].x === c.y < corners[(i + 2) % 4].y ? 'cursor-nwse-resize' : 'cursor-nesw-resize'}>
            {/* Room for a finger. */}
            <circle cx={c.x} cy={c.y} r={22} fill="transparent" />
            <circle cx={c.x} cy={c.y} r={8} fill="white" stroke={SELECTED} strokeWidth={2.5} />
          </g>
        ))}
    </g>
  )
}

const TOOL = 'pointer-events-auto flex min-h-11 items-center gap-2 rounded-full bg-white px-5 font-semibold text-blue-600 shadow-md active:bg-slate-50'

function Tool({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" onClick={onClick} className={TOOL}>
      {children}
    </button>
  )
}

/** Uploads an image, and adds it as a plan. The appliance's refusal goes to the notification bar. */
function AddPlan({ add }: { add: (image: Parameters<typeof addPlan>[2]) => void }) {
  const { hint, pending, send } = useSend()
  const upload = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0]
    // The same file chosen again is a change again.
    e.target.value = ''
    if (!file) return
    send('add', async () => {
      const { data } = await write(api.POST('/api/v1/floor-plans/images', { ...fileRequest(file.size), body: file as never, bodySerializer: (body: unknown) => body as Blob, headers: { 'Content-Type': file.type || 'application/octet-stream' } }))
      if (data) add(data)
    })
  }
  return (
    <label {...blocked(hint)} className={cx(TOOL, 'focus-within:ring-2 focus-within:ring-blue-500', hint ? 'cursor-not-allowed opacity-40' : 'cursor-pointer')}>
      <input type="file" accept="image/png,image/jpeg,image/webp" aria-label="Add floor plan" disabled={!!hint || !!pending} onChange={upload} className="sr-only" />
      Add floor plan
      {pending && <Spinner />}
    </label>
  )
}
