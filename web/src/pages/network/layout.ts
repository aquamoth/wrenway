// Where everything of the wiring scheme goes (plain logic, no drawing), as on variant B of
// prototype/network-wiring (#140): one item drawn large, what it hangs off above it (or, for the
// router, the Internet), and its neighbours below it, one under the other in port order, each cable
// from its own port to the neighbour's uplink. A neighbour folded open shows its own neighbours in
// place, one step in.
//
// **No two cables cross.** Under each parent every cable drops from its port to a lane of its own,
// runs right to a gutter of its own at the right edge, down to its neighbour, and left into the
// neighbour's uplink. Port order runs left to right along the parent, and top to bottom down the
// neighbours, so the first port's cable is the innermost: the lowest lane, the gutter nearest the
// neighbours, the topmost neighbour; each later port's goes round it. Devices sit in rows, as many as
// fit, left to right in port order, each elbow a step lower than the one before, so their cables
// stay apart too. (The prototype ran its gutters on the left, where port order top to bottom can't
// keep the lanes from crossing the gutters; on the right it can.)
//
// Everything is in CSS pixels of a scheme as wide as the screen gives it: a phone's width first.
import { DEVICE, shapeOf, type Point, type Shape } from './shapes'
import type { Attach, Node } from './scheme'

/** One item where it is drawn: its body's top-left corner, and how much it is scaled. */
export type Placed = {
  node: Node
  shape: Shape
  x: number
  y: number
  scale: number
  /** The item drawn large, what it hangs off, or a neighbour below. */
  role: 'focus' | 'up' | 'neighbour'
  /** A neighbour with neighbours of its own: whether they are shown in place. */
  fold?: 'folded' | 'unfolded'
  /** How it hangs off its parent, where the scheme shows its parent. */
  attach?: Attach
}

/** One cable, from its parent's port (`points[0]`) to the item's uplink (the last point), as straight runs. */
export type Cable = {
  /** The item at its far end, by key; `internet` for the router's WAN cable. */
  to: string
  /** The item at its near end, by key; `internet` for the router's WAN cable. */
  from: string
  points: Point[]
  attach?: Attach
  /** A slow cable's speed badge (SPEED), its centre: on the cable, where no other cable runs under it. */
  badge?: Point
}

export type Layout = {
  width: number
  height: number
  placed: Placed[]
  cables: Cable[]
  /** The Internet, above the router: its circle's top-left corner. */
  internet?: Point
}

/** The room above an item of infrastructure for its name. */
export const LABEL = 20
/** The Internet's circle. */
export const INTERNET = 36
/** The fold button right of a neighbour that has neighbours of its own. */
export const FOLD = { gap: 8, size: 26 }
/**
 * A Wi-Fi device's signal badge, where it sits on the device: centred on its wire, just above its
 * icon, where the cable comes down to it. The elbows of the cables to the devices left of it in its
 * row run above it, so it covers no other cable.
 */
export const SIGNAL = { w: 64, h: 18, left: (DEVICE.w - 64) / 2, top: DEVICE.iconTop - 1 - 18 }
/**
 * A slow cable's speed badge: where a device's signal badge would be on a device's wire (a cable is no
 * Wi-Fi, so never both), and on a switch's or an access point's in the middle of its elbow, the run
 * across to its uplink, above the item's name, and kept left of its gutter, which later cables' run
 * right of.
 */
export const SPEED = { w: 44, h: 18 }
const MARGIN = 8
/** From one device to the next in a row, and from one device's elbow to the next. */
const DEVICE_PITCH = DEVICE.w + 6
const ELBOW_STEP = 7
/** How much bigger the item in focus is drawn, at most. */
const FOCUS_SCALE = 1.5

/**
 * Lays out the item in `focus`, what it hangs off (`up`; none for the router, which hangs off the
 * Internet), and its neighbours, with the neighbours in `open` (by key) unfolded, `width` pixels wide.
 */
export function layout(focus: Node, up: { parent: Node; attach: Attach } | undefined, open: ReadonlySet<string>, width: number): Layout {
  const placed: Placed[] = []
  const cables: Cable[] = []
  const right = width - 4

  // Above: what the item hangs off, at its natural size at most; or the Internet.
  let top: number
  let upFrom: Point | undefined
  if (up) {
    const shape = shapeOf(up.parent)
    const scale = Math.min(1, (width - 2 * MARGIN) / shape.w)
    const x = (width - shape.w * scale) / 2
    placed.push({ node: up.parent, shape, x, y: LABEL, scale, role: 'up' })
    upFrom = at({ x, y: LABEL, scale }, shape.outlets(up.parent.children)[up.parent.children.indexOf(up.attach)])
    top = LABEL + shape.h * scale
  } else {
    top = LABEL + INTERNET
  }

  // The item in focus, as large as fits left of its neighbours' gutters.
  const shape = shapeOf(focus)
  const region = { left: MARGIN, right }
  const inner = innermost(focus.children.length, region)
  const room = inner - 12 - MARGIN
  const scale = Math.max(0.3, Math.min(FOCUS_SCALE, room / shape.w))
  const box = { x: MARGIN + Math.max(0, (room - shape.w * scale) / 2), y: top + 34 + LABEL, scale }
  placed.push({ node: focus, shape, ...box, role: 'focus', attach: up?.attach })

  if (up && upFrom) {
    const to = at(box, shape.uplink(up.attach.uplink))
    const mid = top + 14
    const badge = up.attach.slow ? { x: (upFrom.x + to.x) / 2, y: mid } : undefined
    cables.push({ from: up.parent.key, to: focus.key, points: [upFrom, { x: upFrom.x, y: mid }, { x: to.x, y: mid }, to], attach: up.attach, badge })
  } else {
    const wan = focus.ports.find((p) => p.wan)?.port
    const to = at(box, shape.uplink(wan))
    const internet = { x: to.x - INTERNET / 2, y: LABEL }
    cables.push({ from: 'internet', to: focus.key, points: [{ x: to.x, y: LABEL + INTERNET }, to] })
    return finish(placed, cables, width, lay(focus, box, region), internet)
  }
  return finish(placed, cables, width, lay(focus, box, region))

  /**
   * Lays out `parent`'s neighbours under it (its body at `box`) in `region`, and their cables;
   * answers how far down they reach.
   */
  function lay(parent: Node, box: { x: number; y: number; scale: number }, region: { left: number; right: number }): number {
    const pshape = shapeOf(parent)
    const outs = pshape.outlets(parent.children).map((p) => at(box, p))
    // Left to right along the parent: port order, and whatever is on no port after.
    const kids = parent.children.map((attach, i) => ({ attach, out: outs[i] })).sort((a, b) => a.out.x - b.out.x)
    const bottom = box.y + pshape.h * box.scale
    const n = kids.length
    if (!n) return bottom
    const step = stepFor(n, region)
    const gutter = (i: number) => region.right - (n - 1 - i) * step
    const inner = gutter(0)
    const lane = (i: number) => bottom + 14 + (n - 1 - i) * step
    let y = bottom + 14 + (n - 1) * step + 22

    const cable = (i: number, to: Point, elbow: number) => {
      const { attach, out } = kids[i]
      let badge: Point | undefined
      if (attach.slow && attach.item.kind === 'device') badge = { x: to.x, y: to.y - DEVICE.iconTop + SIGNAL.top + SIGNAL.h / 2 }
      else if (attach.slow) badge = { x: Math.min((to.x + gutter(i)) / 2, gutter(i) - SPEED.w / 2 - 2), y: elbow }
      cables.push({
        from: parent.key,
        to: attach.item.key,
        attach,
        badge,
        points: [out, { x: out.x, y: lane(i) }, { x: gutter(i), y: lane(i) }, { x: gutter(i), y: elbow }, { x: to.x, y: elbow }, to],
      })
    }

    for (let i = 0; i < n; ) {
      const { attach } = kids[i]
      if (attach.item.kind === 'device') {
        // A row of devices, as many as fit left of the gutters, the first port's leftmost and its
        // elbow highest.
        const fit = Math.max(1, Math.floor((inner - 8 - region.left + 6) / DEVICE_PITCH))
        let m = 0
        while (m < fit && i + m < n && kids[i + m].attach.item.kind === 'device') m++
        const rowTop = y + (m - 1) * ELBOW_STEP + 12
        for (let k = 0; k < m; k++) {
          const item = kids[i + k].attach.item
          const dshape = shapeOf(item)
          const dbox = { x: region.left + k * DEVICE_PITCH, y: rowTop, scale: 1 }
          placed.push({ node: item, shape: dshape, ...dbox, role: 'neighbour', attach: kids[i + k].attach })
          cable(i + k, at(dbox, dshape.uplink()), y + k * ELBOW_STEP)
        }
        y = rowTop + DEVICE.h + 18
        i += m
        continue
      }

      // A switch or an access point, its name above it, and the fold right of it. Unfolded, its own
      // neighbours sit under it, one step in, with their gutters inside this parent's.
      const item = attach.item
      const ishape = shapeOf(item)
      const unfolded = open.has(item.key) && item.children.length > 0
      const nested = { left: region.left + 14, right: inner - 10 }
      const limit = Math.min(inner - FOLD.gap - FOLD.size - 8, unfolded ? innermost(item.children.length, nested) - 12 : Infinity)
      const iscale = Math.max(0.3, Math.min(1, (limit - region.left) / ishape.w))
      const ibox = { x: region.left, y: y + 6 + LABEL, scale: iscale }
      placed.push({ node: item, shape: ishape, ...ibox, role: 'neighbour', attach, fold: item.children.length ? (unfolded ? 'unfolded' : 'folded') : undefined })
      cable(i, at(ibox, ishape.uplink(attach.uplink)), y)
      y = ibox.y + ishape.h * iscale
      if (unfolded) y = lay(item, ibox, nested)
      y += 22
      i++
    }
    return y
  }
}

function finish(placed: Placed[], cables: Cable[], width: number, bottom: number, internet?: Point): Layout {
  return { width, height: Math.ceil(bottom + 16), placed, cables, internet }
}

/** A point of a shape, where its body sits on the page. */
function at(box: { x: number; y: number; scale: number }, p: Point): Point {
  return { x: box.x + p.x * box.scale, y: box.y + p.y * box.scale }
}

/** How far apart lanes and gutters are for `n` cables: 6 pixels, closer where there are many. */
function stepFor(n: number, region: { left: number; right: number }): number {
  if (n <= 1) return 6
  return Math.max(3, Math.min(6, Math.min(72, (region.right - region.left) / 4) / (n - 1)))
}

/** The innermost gutter of `n` cables in `region`, so what hangs there stays left of it. */
function innermost(n: number, region: { left: number; right: number }): number {
  return n ? region.right - (n - 1) * stepFor(n, region) : region.right
}
