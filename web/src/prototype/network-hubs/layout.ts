// PROTOTYPE (#161), throwaway: where everything sits on the star-of-hubs map, before the focus
// effect. Each hub (the router, a switch, an access point, an inferred switch) has its children fanned
// around it on straight lines, in port order, in an arc facing away from what it hangs off: the
// router's all round, its internet one spoke among them; any other hub's in 280°. A hub's devices
// sit on a ring as wide as they need, and a hub behind it is as far out as its own fan needs, so the
// line between two hubs is as long as both need to fit their devices.
//
// Then the focus effect (`lens`): a fisheye around the centre of the screen. Near the centre the map
// is drawn at full size; further out, everything is drawn closer in and smaller, so the whole network
// fits on one screen, much as a dock magnifies what is under the pointer.
import { isHub, type Attach, type Item } from './data'

export const PORT = 14 // a port's size
const STEP = 18 // from one port to the next
const PAD = 7

export type Pt = { x: number; y: number }

export type Shape = {
  w: number
  h: number
  /** Each port's centre, from the item's centre. */
  ports: Map<number, Pt>
  /** A round hub (the interfaces variant): its radius. */
  round?: number
}

/**
 * How a hub shows where its lines leave: `ports`, each line from its own port square on the
 * front panel; or `interfaces`, every hub round, with a small numbered circle on its rim for each
 * port in use, turned towards what that port leads to.
 */
export type Variant = 'ports' | 'interfaces'

/** An interface circle's radius. */
export const IFACE = 7.5

/** How many ports of a hub have something on them: its children's, its uplink, its internet. */
export function portsInUse(item: Item): number {
  return item.children.filter((a) => a.port !== undefined).length + (item.kind === 'router' ? (item.wan !== undefined ? 1 : 0) : 1)
}

/**
 * A hub's drawing. With `ports`, a panel lies flat when its fan faces up or down and stands on end
 * when it faces sideways (`upright`), so its ports run the same way as the lines leaving them.
 */
export function shapeOf(item: Item, variant: Variant = 'ports', upright = false): Shape {
  if (variant === 'interfaces' && (item.kind === 'router' || item.kind === 'switch' || item.kind === 'ap')) {
    // Round, and wide enough that its interfaces space out round the rim.
    const base = item.kind === 'ap' ? 20 : 24
    const r = Math.max(base, (portsInUse(item) * (2 * IFACE + 4) * 1.3) / (2 * Math.PI))
    return { w: 2 * r, h: 2 * r, ports: new Map(), round: r }
  }
  if (item.kind === 'router' || item.kind === 'switch') {
    const n = item.ports ?? 0
    const rows = n > 8 ? 2 : 1
    const cols = Math.ceil(n / rows)
    const along = cols * STEP - (STEP - PORT) + 2 * PAD
    const across = rows * STEP - (STEP - PORT) + 2 * PAD
    const [w, h] = upright ? [across, along] : [along, across]
    const ports = new Map<number, Pt>()
    for (let p = 1; p <= n; p++) {
      // Two rows as on the front of a switch: odd ports on top (on the left, stood on end), even ports beside them.
      const [c, r] = rows === 2 ? [Math.floor((p - 1) / 2), (p - 1) % 2] : [p - 1, 0]
      const [x, y] = upright ? [r, c] : [c, r]
      ports.set(p, { x: -w / 2 + PAD + x * STEP + PORT / 2, y: -h / 2 + PAD + y * STEP + PORT / 2 })
    }
    return { w, h, ports }
  }
  if (item.kind === 'ap') return item.model === 'example-ap-puck' ? { w: 40, h: 40, ports: new Map() } : { w: 52, h: 30, ports: new Map() }
  if (item.kind === 'inferred') return { w: 28, h: 28, ports: new Map() }
  return { w: 40, h: 40, ports: new Map() }
}

/** Half the room a device needs along its hub's ring: its name and its group's pill. */
const DEVICE = 40
const RAD = Math.PI / 180

export const INTERNET: Item = { id: 'internet', kind: 'internet', name: 'Internet', children: [] }

/** A round blot of the drawing, in a hub's own frame: the hub at 0,0, facing out along +x. */
type Blot = { x: number; y: number; r: number }

type Plan = {
  item: Item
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

function plan(item: Item, folded: ReadonlySet<string>, root: boolean, variant: Variant): Plan {
  const shape = shapeOf(item, variant)
  const half = Math.hypot(shape.w, shape.h) / 2
  // The router's internet is one of its spokes, on the port it is on, like anything else it has.
  const internet: Attach[] = root && item.wan !== undefined ? [{ port: item.wan, speed: 1000, item: INTERNET }] : []
  const kids = [...(folded.has(item.id) ? [] : item.children), ...internet].sort((a, b) => (a.port ?? 99) - (b.port ?? 99))
  const span = (root ? 360 : 280) * RAD
  const subs = kids.map((a) => (isHub(a.item) ? plan(a.item, folded, false, variant) : undefined))
  // How far a hub's drawing reaches back towards its parent.
  const back = (sub: Plan) => Math.max(0, ...sub.blots.map((b) => b.r - b.x))
  // The devices' ring: as small as their names allow, with room left for the hubs. A hub behind it
  // sits as far out as its own drawing needs to clear this one, and further until every wedge fits
  // the arc: the line to it is as long as both need.
  const devices = subs.filter((s) => !s).length
  // A round hub's name and fold sit closer under it, so its devices keep a little further off.
  let r = shape.round !== undefined ? Math.max(half + 72, 108) : Math.max(half + 56, 92)
  const hubRoom = (subs.length - devices) * 40 * RAD
  while (devices * 2 * Math.atan(DEVICE / r) > span - hubRoom) r *= 1.05
  // Each hub's share of what the devices leave, by what it needs close in; out until it fits it.
  const base = (sub: Plan) => Math.max(r * 1.1, half + back(sub) + 24)
  const deviceNeed = 2 * Math.atan(DEVICE / r)
  const close = subs.map((s) => (s ? wedge(s, base(s)) + 6 * RAD : 0))
  const left = span - devices * deviceNeed
  const total = close.reduce((a, b) => a + b, 0)
  const dists = subs.map((s, i) => {
    if (!s) return r
    let d = base(s)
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
  return { item, kids: placed, blots }
}

export type Placed = {
  item: Item
  x: number
  y: number
  /** What it hangs off, and how. */
  parent?: Item
  attach?: Attach
  /** Its children are folded away. */
  folded: boolean
  /** Its fan faces sideways, so a panel stands on end (the ports variant). */
  upright: boolean
}

/**
 * Which way a hub's fan runs, so its ports read as on its front, left to right: from left to right
 * when the fan faces down or up, from top to bottom when it faces sideways. The router's runs
 * clockwise from its biggest spoke, which points along the screen's longer side. A plan's wedges are the same either way.
 */
function mirror(outward: number, root: boolean): 1 | -1 {
  if (root) return -1
  const sin = Math.sin(outward)
  const cos = Math.cos(outward)
  if (Math.abs(sin) > 0.38) return sin > 0 ? 1 : -1
  return cos > 0 ? -1 : 1
}

/** Every item where it sits, the root at 0,0 with its biggest spoke facing `down` (an angle). */
export function layout(root: Item, folded: ReadonlySet<string>, down: number, variant: Variant): Map<string, Placed> {
  const out = new Map<string, Placed>()
  const place = (p: Plan, x: number, y: number, outward: number, parent?: Item, attach?: Attach) => {
    out.set(p.item.id, { item: p.item, x, y, parent, attach, folded: folded.has(p.item.id) && p.item.children.length > 0, upright: !!parent && Math.abs(Math.cos(outward)) > Math.abs(Math.sin(outward)) })
    const m = mirror(outward, !parent)
    for (const k of p.kids) {
      const a = outward + m * k.angle
      const cx = x + Math.cos(a) * k.dist
      const cy = y + Math.sin(a) * k.dist
      if (k.plan) place(k.plan, cx, cy, a, p.item, k.attach)
      else out.set(k.attach.item.id, { item: k.attach.item, x: cx, y: cy, parent: p.item, attach: k.attach, folded: false, upright: false })
    }
  }
  place(plan(root, folded, true, variant), 0, 0, down)
  return out
}

export type Lens = {
  /** The screen's size, and where its centre is. */
  w: number
  h: number
  /** The map point at the centre of the screen. */
  centre: Pt
  zoom: number
}

/** Where a map point is drawn, and at what size, under the focus effect. */
export function lens(l: Lens, p: Pt): { x: number; y: number; scale: number } {
  const lx = Math.max(120, l.w / 2 - 20)
  const ly = Math.max(120, l.h / 2 - 30)
  const vx = (p.x - l.centre.x) * l.zoom
  const vy = (p.y - l.centre.y) * l.zoom
  const s = Math.hypot(vx / lx, vy / ly)
  // Nearly flat around the centre, then closer in and smaller further out, never past the edge: a
  // point s out (1 at the edge) is drawn at s / (1 + s⁴)^¼, at the size of how much it is squeezed.
  const g = (1 + s ** 4) ** -0.25
  const squeeze = g ** 5
  return { x: l.w / 2 + vx * g, y: l.h / 2 + vy * g, scale: l.zoom * Math.max(0.2, squeeze ** 0.8) }
}
