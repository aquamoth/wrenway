// Where everything sits on the network map (plain logic, no drawing), a star of hubs as the #161
// prototype settled. Each hub (the router, a switch, an access point, an inferred switch) has what
// hangs off it fanned round it on straight lines, in port order, in an arc facing away from what it
// hangs off: the router's all the way round, the Internet one spoke among them, on the port it is on;
// any other hub's in 280°. A hub's devices sit on a ring as small as their names allow, and a hub
// behind it as far out as its own fan needs, so the line between two hubs is as long as both need to
// fit their devices.
//
// Then the focus (`lens`): a fisheye round the centre of the screen. Near the centre the map is drawn
// at full size; further out, everything is drawn closer in and smaller, so the whole network fits on
// one screen, much as a dock magnifies what is under the pointer. The owner can turn it off, for a flat map
// (#477).
//
// An item the owner placed (#419, plans.ts) sits where they put it, and what hangs off it and isn't placed
// is fanned round it there, away from what it hangs off itself. The fan it would have been in closes up.
import { isHub, shapeOf, wanOf } from './shapes'
import type { Attach, Node } from './tree'

export type Pt = { x: number; y: number }

/** The Internet, as the map draws it: on the router's WAN port. */
export const INTERNET: Node = { key: 'internet', id: 'internet', kind: 'internet', name: 'Internet', online: true, ports: [], children: [] }

/** Half the room a device needs along its hub's ring: its name and its group's mark. */
const DEVICE = 40
/** How much further out a hub sets its devices when one of their lines carries a badge, so a short line has room for it. */
export const BADGE_ROOM = 46
const RAD = Math.PI / 180

/** Whether a line needs room for a question mark, a Wi-Fi signal or a slow cable's speed. */
export const badged = (a: Attach) => !!a.unknown || (a.wifi && a.signal !== undefined) || (!!a.slow && a.speed !== undefined)

/** A round blot of the drawing, in a hub's own frame: the hub at 0,0, facing out along +x. */
type Blot = { x: number; y: number; r: number }

/** Where the owner placed items, by key. */
type Places = ReadonlyMap<string, Pt>

type Plan = {
  node: Node
  kids: { attach: Attach; angle: number; dist: number; plan?: Plan }[]
  /** Everything it draws, in its own frame. */
  blots: Blot[]
}

/** How wide an angle a hub's drawing takes, seen from its parent `d` away. */
function wedge(sub: Plan, d: number): number {
  let half = 0
  for (const b of sub.blots) {
    const x = d + b.x
    const len = Math.hypot(x, b.y)
    half = Math.max(half, Math.abs(Math.atan2(b.y, x)) + Math.asin(Math.min(1, b.r / Math.max(len, b.r))))
  }
  return 2 * half
}

/** What hangs off a hub, the router's Internet among it where the home has one, in port order; what is on no port after, as it came. */
export function spokes(node: Node, root: boolean): Attach[] {
  const { usb, ...drawn } = node.internet ?? {}
  const internet: Attach[] = root && node.internet !== null ? [{ port: wanOf(node), usb, wifi: false, down: node.internetDown, item: node.internet ? { ...INTERNET, ...drawn } : INTERNET }] : []
  return [...node.children, ...internet].map((a, i) => ({ a, i })).sort((x, y) => (x.a.port ?? Infinity) - (y.a.port ?? Infinity) || x.i - y.i).map(({ a }) => a)
}

function plan(node: Node, root: boolean, places: Places): Plan {
  const shape = shapeOf(node, root)
  const half = Math.hypot(shape.w, shape.h) / 2
  const kids = spokes(node, root).filter((a) => !places.has(a.item.key))
  const span = (root ? 360 : 280) * RAD
  const subs = kids.map((a) => (isHub(a.item) ? plan(a.item, false, places) : undefined))
  // How far a hub's drawing reaches back towards its parent.
  const back = (sub: Plan) => Math.max(0, ...sub.blots.map((b) => b.r - b.x))
  // The devices' ring: as small as their names allow, with room left for the hubs. A hub behind it
  // sits as far out as its own drawing needs to clear this one, and further until every wedge fits
  // the arc: the line to it is as long as both need.
  const devices = subs.filter((s) => !s).length
  // A round hub's name sits closer under it, so its devices keep a little further off.
  let r = shape.round !== undefined ? Math.max(half + 72, 108) : Math.max(half + 56, 92)
  const hubRoom = (subs.length - devices) * 40 * RAD
  while (devices * 2 * Math.atan(DEVICE / r) > span - hubRoom) r *= 1.05
  // A badge on a device's line needs a stretch of line of its own, clear of the hub and of the
  // device's icon and name.
  if (kids.some((a) => !isHub(a.item) && badged(a))) r += BADGE_ROOM
  // Each hub's share of what the devices leave, by what it needs close in; out until it fits it. A hub
  // whose line carries a badge (an extender's signal) sits further out, for the badge's room.
  const base = (sub: Plan, i: number) => Math.max(r * 1.1, half + back(sub) + 24) + (badged(kids[i]) ? BADGE_ROOM : 0)
  const deviceNeed = 2 * Math.atan(DEVICE / r)
  const close = subs.map((s, i) => (s ? wedge(s, base(s, i)) + 6 * RAD : 0))
  const left = span - devices * deviceNeed
  const total = close.reduce((a, b) => a + b, 0)
  const dists = subs.map((s, i) => {
    if (!s) return r
    let d = base(s, i)
    const share = total > left ? (left * close[i]) / total : Infinity
    for (let k = 0; k < 200 && wedge(s, d) + 6 * RAD > share; k++) d += 10
    return d
  })
  const needs = subs.map((s, i) => (s ? wedge(s, dists[i]) + 6 * RAD : deviceNeed))
  // Some air between the wedges, and the fan turned so its biggest child points straight out, as far
  // as the arc allows: the chain of hubs runs on outward.
  const slack = Math.max(0, span - needs.reduce((a, b) => a + b, 0))
  const wedges = needs.map((n) => n + Math.min(slack / Math.max(1, needs.length), 24 * RAD))
  const free = span - wedges.reduce((a, b) => a + b, 0)
  const centres: number[] = []
  let at = span / 2 - free / 2
  for (const w of wedges) {
    centres.push(at - w / 2)
    at -= w
  }
  const big = close.reduce((best, n, i) => (subs[i] && n > (subs[best] ? close[best] : 0) ? i : best), 0)
  // All round the router, any turn will do.
  const turn = !subs[big] ? 0 : root ? -centres[big] : Math.max(-free / 2, Math.min(free / 2, -centres[big]))
  const placed = kids.map((attach, i) => ({ attach, angle: kids.length === 1 ? 0 : centres[i] + turn, dist: dists[i], plan: subs[i] }))
  const blots: Blot[] = [{ x: 0, y: 0, r: half + 16 }]
  for (const k of placed) {
    const cos = Math.cos(k.angle)
    const sin = Math.sin(k.angle)
    const at = { x: cos * k.dist, y: sin * k.dist }
    if (!k.plan) blots.push({ ...at, r: DEVICE })
    else for (const b of k.plan.blots) blots.push({ x: at.x + b.x * cos - b.y * sin, y: at.y + b.x * sin + b.y * cos, r: b.r })
  }
  return { node, kids: placed, blots }
}

/** One item where it sits on the map, before the focus: its centre, and what it hangs off and how. */
export type Placed = { node: Node; x: number; y: number; parent?: Node; attach?: Attach }

/**
 * Which way a hub's fan runs, so its lines read as the ports on its front, left to right: from left
 * to right when the fan faces down or up, from top to bottom when it faces sideways. The router's runs
 * clockwise. A plan's wedges are the same either way.
 */
function mirror(outward: number, root: boolean): 1 | -1 {
  if (root) return -1
  const sin = Math.sin(outward)
  const cos = Math.cos(outward)
  if (Math.abs(sin) > 0.38) return sin > 0 ? 1 : -1
  return cos > 0 ? -1 : 1
}

/** Every item by key, where it sits: at its place in `places`, or by what it hangs off; the router at 0,0 where it has none, with its biggest spoke facing `down` (an angle: down on a phone, sideways on a laptop). */
export function layout(root: Node, down: number, places: Places = new Map()): Map<string, Placed> {
  const out = new Map<string, Placed>()
  const place = (p: Plan, x: number, y: number, outward: number, parent?: Node, attach?: Attach) => {
    out.set(p.node.key, { node: p.node, x, y, parent, attach })
    const m = mirror(outward, !parent)
    for (const k of p.kids) {
      const a = outward + m * k.angle
      const cx = x + Math.cos(a) * k.dist
      const cy = y + Math.sin(a) * k.dist
      if (k.plan) place(k.plan, cx, cy, a, p.node, k.attach)
      else out.set(k.attach.item.key, { node: k.attach.item, x: cx, y: cy, parent: p.node, attach: k.attach })
    }
  }
  /** A hub with what is fanned round it, and then each item placed that hangs off any of them. */
  const drop = (hub: Node, at: Pt, outward: number, parent?: Node, attach?: Attach) => {
    const fan = plan(hub, !parent, places)
    place(fan, at.x, at.y, outward, parent, attach)
    placedUnder(fan)
  }
  const placedUnder = (p: Plan) => {
    const from = out.get(p.node.key)!
    for (const attach of spokes(p.node, !from.parent)) {
      const at = places.get(attach.item.key)
      if (!at) continue
      if (isHub(attach.item)) drop(attach.item, at, Math.atan2(at.y - from.y, at.x - from.x), p.node, attach)
      else out.set(attach.item.key, { node: attach.item, x: at.x, y: at.y, parent: p.node, attach })
    }
    for (const k of p.kids) if (k.plan) placedUnder(k.plan)
  }
  drop(root, places.get(root.key) ?? { x: 0, y: 0 }, down)
  return out
}

/** The view: the screen's size, the map point at its centre, and the zoom; `flat` without the focus, while the owner arranges the map or has the fisheye off (#477), and `spacing` then how close together its items are, to draw them larger where they have the room. */
export type Lens = { w: number; h: number; centre: Pt; zoom: number; flat?: boolean; spacing?: number }

/** What a view that shows everything keeps free round it: room for an item's name, and a little beside a floor plan. */
const ROOM = { item: { x: 40, y: 56 }, plan: { x: 16, y: 16 } }

/** The flat view that shows all of the items and the floor plans' corners, with `foot` kept free at the bottom of the screen and `head` at its top. */
export function fit(items: Pt[], corners: Pt[], size: { w: number; h: number }, foot = 0, head = 0): { centre: Pt; zoom: number } {
  const all = [...items, ...corners]
  const mid = (values: number[]) => (Math.min(...values) + Math.max(...values)) / 2
  const centre = { x: mid(all.map((p) => p.x)), y: mid(all.map((p) => p.y)) }
  const zoomFor = (points: Pt[], room: Pt) => points.map((p) => Math.min((size.w / 2 - room.x) / Math.abs(p.x - centre.x), ((size.h - foot - head) / 2 - room.y) / Math.abs(p.y - centre.y)))
  const zoom = Math.max(0.02, Math.min(1.2, ...zoomFor(items, ROOM.item), ...zoomFor(corners, ROOM.plan)))
  return { centre: { x: centre.x, y: centre.y + (foot - head) / 2 / zoom }, zoom }
}

/** How far from the centre the focus draws the farthest things, across and up. */
export const reach = (l: Lens): Pt => ({ x: Math.max(120, l.w / 2 - 20), y: Math.max(120, l.h / 2 - 30) })

/** How small and how large items are drawn on a flat map, however far it is zoomed: small enough for their rooms, and large enough to grab; no smaller than `roomy` where their names have the room. */
const FLAT_SCALE = { least: 0.5, roomy: 0.7, most: 1.2 }

/** How close together items are, on the map: what three in four have to the nearest other, at least, so that two side by side don't shrink the rest. */
export function spacing(items: Pt[]): number {
  const nearest = items.map((p) => Math.min(...items.filter((q) => q !== p).map((q) => Math.hypot(p.x - q.x, p.y - q.y))))
  return nearest.sort((a, b) => a - b)[Math.floor(nearest.length / 4)]
}

/** The size items have on a flat map. */
function flatScale({ zoom, spacing = 0 }: Lens): number {
  const { least, roomy, most } = FLAT_SCALE
  const fits = (zoom * spacing) / (2 * DEVICE)
  return Math.min(most, Math.max(zoom, least, Math.min(roomy, fits)))
}

/** Where a map point is drawn on screen, and at what size, under the focus. */
export type Drawn = { x: number; y: number; scale: number }

/** Where a map point is drawn, and at what size, under the focus effect. The floor plans are bent the same way (PlanCanvas.tsx). */
export function lens(l: Lens, p: Pt): Drawn {
  const { x: lx, y: ly } = reach(l)
  const vx = (p.x - l.centre.x) * l.zoom
  const vy = (p.y - l.centre.y) * l.zoom
  if (l.flat) return { x: l.w / 2 + vx, y: l.h / 2 + vy, scale: flatScale(l) }
  const s = Math.hypot(vx / lx, vy / ly)
  // Nearly flat round the centre, then closer in and smaller further out, never past the edge: a point
  // s out (1 at the edge) is drawn at s / (1 + s⁴)^¼, at the size of how much it is squeezed.
  const g = (1 + s ** 4) ** -0.25
  const squeeze = g ** 5
  return { x: l.w / 2 + vx * g, y: l.h / 2 + vy * g, scale: l.zoom * Math.max(0.2, squeeze ** 0.8) }
}
