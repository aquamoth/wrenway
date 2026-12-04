import { describe, expect, it } from 'vitest'
import { SIGNAL, SPEED, layout, type Cable, type Layout } from './layout'
import { index, type Attach, type Node } from './scheme'
import { PORT, type Point } from './shapes'

// Households to lay out, made up: the router with four ports, switches of 8 and 16 ports, an access
// point, an inferred switch, and devices on ports, on no port and on Wi-Fi.

let next = 0
const device = (name: string): Node => ({ key: `device:${++next}`, id: String(next), kind: 'device', name, online: true, group: 'home', ports: [], children: [] })
const ports = (n: number, wan?: number) => Array.from({ length: n }, (_, i) => ({ port: i + 1, wan: i + 1 === wan }))
const item = (kind: Node['kind'], name: string, n: number, children: Attach[], model?: string): Node => ({ key: `item:${++next}`, id: String(next), kind, name, model, online: true, ports: ports(n), children })
const router = (children: Attach[]): Node => ({ key: 'item:appliance', id: 'appliance', kind: 'appliance', name: 'Router', online: true, ports: ports(4, 1), children })
const on = (port: number | undefined, node: Node, uplink?: number): Attach => ({ port, uplink, wifi: false, speed: 1000, item: node })
const wifi = (node: Node, signal?: number): Attach => ({ wifi: true, signal, item: node })
const devices = (n: number, from = 1) => Array.from({ length: n }, (_, i) => on(from + i, device(`device ${from + i}`)))
/** A cable slower than both its ends can: its speed shown on the wire. */
const slowly = (a: Attach): Attach => ({ ...a, speed: 100, slow: true })

/** A household with something of each kind, a switch with many devices, and slow cables here and there. */
function household(): Node {
  const attic = item('access_point', 'Attic AP', 0, [wifi(device('tablet'), -48), wifi(device('phone'), -71), wifi(device('watch'))])
  const desk = item('inferred_switch', 'Inferred switch on port 7', 0, [on(undefined, device('laptop')), on(undefined, device('a virtual machine'))])
  const [four, five, six] = devices(3, 4)
  const hall = item('switch', 'Hall switch', 8, [on(2, device('printer')), on(3, attic, 1), four, slowly(five), six, slowly(on(7, desk)), on(undefined, device('somewhere behind it'))], 'Example GS-8')
  const office = item('switch', 'Office switch', 16, [...devices(13, 1).map((a, i) => (i === 12 ? slowly(a) : a)), on(16, item('switch', 'Lab switch', 0, [on(undefined, device('lab pc'))]), 1)], 'Example GS-16')
  return router([slowly(on(2, device('desktop'))), slowly(on(3, hall, 8)), on(4, office, 15), on(undefined, device('not heard since the restart')), on(undefined, item('switch', 'Shed switch', 0, []))])
}

/** Every infrastructure item in the tree unfolded, or none. */
const everything = (root: Node) => new Set([...index(root).values()].map(({ node }) => node.key))

type Segment = [Point, Point]
const segments = (c: Cable): Segment[] => c.points.slice(1).map((p, i) => [c.points[i], p])
const span = (a: number, b: number) => [Math.min(a, b), Math.max(a, b)]
/** Whether two straight runs, each across or down, meet anywhere, touching included. */
function meet([a1, a2]: Segment, [b1, b2]: Segment): boolean {
  const [ax1, ax2] = span(a1.x, a2.x)
  const [bx1, bx2] = span(b1.x, b2.x)
  const [ay1, ay2] = span(a1.y, a2.y)
  const [by1, by2] = span(b1.y, b2.y)
  return ax1 <= bx2 + 0.01 && bx1 <= ax2 + 0.01 && ay1 <= by2 + 0.01 && by1 <= ay2 + 0.01
}

function crossings(l: Layout): string[] {
  const found: string[] = []
  l.cables.forEach((a, i) =>
    l.cables.slice(i + 1).forEach((b) => {
      if (segments(a).some((s) => segments(b).some((t) => meet(s, t)))) found.push(`${a.from}→${a.to} and ${b.from}→${b.to}`)
    }),
  )
  return found
}

/**
 * Checks each Wi-Fi device's signal badge sits on its own wire, just above its icon, and each slow
 * cable's speed badge on its cable, and that no other cable runs under either.
 */
function checkBadges(l: Layout) {
  for (const p of l.placed) {
    if (p.attach?.signal === undefined) continue
    const box = { left: p.x + SIGNAL.left, right: p.x + SIGNAL.left + SIGNAL.w, top: p.y + SIGNAL.top, bottom: p.y + SIGNAL.top + SIGNAL.h }
    const own = l.cables.find((c) => c.to === p.node.key)!
    const end = own.points.at(-1)!
    expect(end.x > box.left && end.x < box.right && end.y >= box.bottom, `${p.node.name}: its badge on its wire, above its icon`).toBe(true)
    clear(l, box, own, p.node.name)
  }
  for (const own of l.cables) {
    if (!own.attach?.slow) continue
    const at = own.badge!
    expect(at, `${own.to}: a slow cable has its speed on it`).toBeDefined()
    const box = { left: at.x - SPEED.w / 2, right: at.x + SPEED.w / 2, top: at.y - SPEED.h / 2, bottom: at.y + SPEED.h / 2 }
    const on = segments(own).some(([a, b]) => meet([a, b], [at, at]))
    expect(on, `${own.to}: its speed badge on its cable`).toBe(true)
    clear(l, box, own, own.to)
  }
}

/** Checks no cable but `own` runs under `box`. */
function clear(l: Layout, box: { left: number; right: number; top: number; bottom: number }, own: Cable, name: string) {
  const edges: Segment[] = [
    [{ x: box.left, y: box.top }, { x: box.right, y: box.top }],
    [{ x: box.left, y: box.bottom }, { x: box.right, y: box.bottom }],
    [{ x: box.left, y: box.top }, { x: box.left, y: box.bottom }],
    [{ x: box.right, y: box.top }, { x: box.right, y: box.bottom }],
  ]
  const inside = (q: Point) => q.x > box.left && q.x < box.right && q.y > box.top && q.y < box.bottom
  for (const c of l.cables.filter((c) => c !== own)) {
    const under = segments(c).some((s) => inside(s[0]) || edges.some((e) => meet(s, e)))
    expect(under, `${c.from}→${c.to} under ${name}'s badge`).toBe(false)
  }
}

/** Checks every cable runs from its parent's port to its item's uplink, in straight runs across or down. */
function checkEnds(l: Layout) {
  const where = new Map(l.placed.map((p) => [p.node.key, p]))
  for (const c of l.cables) {
    for (const [a, b] of segments(c)) expect(a.x === b.x || a.y === b.y, `${c.to}: a run across or down`).toBe(true)
    const start = c.points[0]
    const end = c.points.at(-1)!
    const child = where.get(c.to)!
    const box = (p: { x: number; y: number }, scale: number, x: number) => [p.x + x * scale, p.x + (x + PORT) * scale]
    // It lands on its item: on its uplink port's top, or on top of it.
    if (child.node.kind === 'device') {
      expect(end).toEqual({ x: child.x + (child.shape.w / 2) * child.scale, y: child.y + 4 * child.scale })
    } else {
      expect(end.y, `${c.to}: on its top`).toBeCloseTo(child.y)
      const uplink = c.attach?.uplink ?? child.node.ports.find((p) => p.wan)?.port
      const port = child.shape.boxes.find((b) => b.port === uplink)
      if (port) {
        const [left, right] = box(child, child.scale, port.x)
        expect(end.x, `${c.to}: on its uplink port ${uplink}`).toBeGreaterThanOrEqual(left)
        expect(end.x, `${c.to}: on its uplink port ${uplink}`).toBeLessThanOrEqual(right)
      } else {
        expect(end.x, `${c.to}: on the middle of its top`).toBeCloseTo(child.x + (child.shape.w / 2) * child.scale)
      }
    }
    if (c.from === 'internet') {
      expect(start).toEqual({ x: l.internet!.x + 18, y: l.internet!.y + 36 })
      continue
    }
    // It leaves its parent at the bottom: under its port, or, on no port, under none.
    const parent = where.get(c.from)!
    expect(start.y, `${c.to}: from the bottom of ${c.from}`).toBeCloseTo(parent.y + parent.shape.h * parent.scale)
    expect(start.x).toBeGreaterThan(parent.x)
    expect(start.x).toBeLessThan(parent.x + parent.shape.w * parent.scale)
    // On a panel of two rows the ports above one another share a column; their cables keep apart
    // (no two cross), each on its own side of the column's middle.
    const port = parent.shape.boxes.find((b) => b.port === c.attach?.port)
    for (const b of parent.shape.boxes) {
      const [left, right] = box(parent, parent.scale, b.x)
      const under = start.x >= left && start.x <= right
      expect(under, `${c.to}: ${b.x === port?.x ? 'under' : 'not under'} port ${b.port} of ${c.from}`).toBe(b.x === port?.x)
    }
  }
}

describe('the wiring scheme', () => {
  for (const width of [358, 390, 736, 1200]) {
    describe(`${width} pixels wide`, () => {
      it('lays out the router and what is on its ports with no two cables crossing, each from its port to its neighbour’s uplink', () => {
        const root = household()
        for (const open of [new Set<string>(), everything(root)]) {
          const l = layout(root, undefined, open, width)
          expect(crossings(l)).toEqual([])
          checkEnds(l)
          checkBadges(l)
          // One cable to each item drawn: the Internet to the router, each port to its neighbour.
          expect(l.cables).toHaveLength(l.placed.length)
          const neighbours = l.placed.filter((p) => p.role === 'neighbour').length
          expect(neighbours).toBe(open.size ? index(root).size - 1 : root.children.length)
        }
      })

      it('lays out each switch in focus, with what it hangs off above and its own neighbours below', () => {
        const root = household()
        const all = index(root)
        for (const { node, up } of all.values()) {
          if (node.kind === 'device' || !up) continue
          for (const open of [new Set<string>(), everything(root)]) {
            const l = layout(node, up, open, width)
            expect(crossings(l), node.name).toEqual([])
            checkEnds(l)
            checkBadges(l)
            expect(l.placed.find((p) => p.role === 'up')?.node).toBe(up.parent)
            expect(l.cables).toHaveLength(l.placed.length - 1)
          }
        }
      })
    })
  }

  it('puts the router’s neighbours under it in port order, top to bottom, devices in rows left to right', () => {
    const root = router([on(4, device('third')), on(2, device('first')), on(3, device('second'))])
    root.children.sort((a, b) => a.port! - b.port!)
    const l = layout(root, undefined, new Set(), 390)
    const at = (name: string) => l.placed.find((p) => p.node.name === name)!
    expect(at('first').x).toBeLessThan(at('second').x)
    expect(at('second').x).toBeLessThan(at('third').x)
    expect(at('first').y).toBe(at('third').y)
  })

  it('keeps every Wi-Fi device’s signal badge clear of the other cables on an access point with many', () => {
    const many = Array.from({ length: 11 }, (_, i) => wifi(device(`phone ${i + 1}`), -40 - 5 * i))
    const attic = item('access_point', 'Attic AP', 0, many)
    const root = router([on(2, attic, 1)])
    for (const width of [358, 390, 736]) {
      const l = layout(attic, { parent: root, attach: root.children[0] }, new Set(), width)
      expect(l.placed.filter((p) => p.attach?.signal !== undefined)).toHaveLength(11)
      checkBadges(l)
    }
  })

  it('folds a neighbour’s own neighbours away until it is unfolded', () => {
    const hall = item('switch', 'Hall switch', 8, devices(3))
    const root = router([on(3, hall, 8)])
    const folded = layout(root, undefined, new Set(), 390)
    expect(folded.placed.find((p) => p.node === hall)?.fold).toBe('folded')
    expect(folded.placed.filter((p) => p.node.kind === 'device')).toHaveLength(0)
    const unfolded = layout(root, undefined, new Set([hall.key]), 390)
    expect(unfolded.placed.find((p) => p.node === hall)?.fold).toBe('unfolded')
    expect(unfolded.placed.filter((p) => p.node.kind === 'device')).toHaveLength(3)
    expect(crossings(unfolded)).toEqual([])
  })

  it('keeps cables apart under a switch with a device on every one of 48 ports', () => {
    const big = item('switch', 'Core switch', 48, devices(47), 'Example GS-48')
    const root = router([on(2, big, 48)])
    for (const width of [358, 1200]) {
      const l = layout(big, { parent: root, attach: root.children[0] }, new Set(), width)
      expect(crossings(l)).toEqual([])
      checkEnds(l)
    }
  })
})
