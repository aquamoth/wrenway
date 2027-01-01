import { describe, expect, it } from 'vitest'
import { BADGE_ROOM, fit, INTERNET, layout, lens, spacing, spokes, type Placed } from './layout'
import type { Attach, Node } from './tree'

// A household as the tree has it: the router (WAN on port 2 of 5) with a desktop on port 1, the hall
// switch on port 3 (its uplink port 8) with devices on its ports, and the attic access point on port 4
// with a phone on its Wi-Fi.

const ports = (n: number, wan?: number) => Array.from({ length: n }, (_, i) => ({ port: i + 1, wan: i + 1 === wan }))
const hub = (key: string, kind: Node['kind'], name: string, children: Attach[] = [], n = 8, wan?: number): Node => ({ key, id: key, kind, name, online: true, ports: ports(n, wan), children })
const device = (id: string, name = `device ${id}`): Node => ({ key: `device:${id}`, id, kind: 'device', name, online: true, group: 'home', ports: [], children: [] })
const on = (port: number | undefined, item: Node, extra: Partial<Attach> = {}): Attach => ({ port, wifi: false, item, ...extra })

function household(hallDevices = 3, signal?: number): Node {
  const hall = hub(
    'item:1',
    'switch',
    'Hall switch',
    Array.from({ length: hallDevices }, (_, i) => on(i + 1, device(`h${i}`))),
  )
  const attic = hub('item:2', 'access_point', 'Attic AP', [{ wifi: true, signal, item: device('phone', 'phone') }], 1)
  return hub('item:appliance', 'appliance', 'Router', [on(1, device('desktop')), on(3, hall, { uplink: 8 }), on(4, attic, { uplink: 1 })], 5, 2)
}

const angle = (from: Placed, to: Placed) => Math.atan2(to.y - from.y, to.x - from.x)
const distance = (a: Placed, b: Placed) => Math.hypot(a.x - b.x, a.y - b.y)
/** The smallest turn between two angles, in degrees. */
const turn = (a: number, b: number) => Math.abs(((((a - b) * 180) / Math.PI + 540) % 360) - 180)

describe('the star of hubs', () => {
  it('has the router in the middle and the Internet as one of its spokes, on its WAN port, in port order', () => {
    const root = household()
    expect(spokes(root, true).map((a) => [a.port, a.item.name])).toEqual([
      [1, 'device desktop'],
      [2, 'Internet'],
      [3, 'Hall switch'],
      [4, 'Attic AP'],
    ])
    const placed = layout(root, Math.PI / 2)
    expect(placed.get('item:appliance')).toMatchObject({ x: 0, y: 0 })
    expect(placed.get(INTERNET.key)).toMatchObject({ parent: root, attach: { port: 2 } })
  })

  it('hangs the Internet off the router with no port while it has no WAN', () => {
    const root = { ...household(), ports: ports(5) }
    expect(spokes(root, true).find((a) => a.item === INTERNET)?.port).toBeUndefined()
  })

  it('points the router’s biggest spoke along the screen’s longer side: down on a phone, sideways on a laptop', () => {
    const root = household(10)
    const phone = layout(root, Math.PI / 2)
    expect(turn(angle(phone.get('item:appliance')!, phone.get('item:1')!), Math.PI / 2)).toBeLessThan(1)
    const laptop = layout(root, 0)
    expect(turn(angle(laptop.get('item:appliance')!, laptop.get('item:1')!), 0)).toBeLessThan(1)
  })

  it('fans a hub’s devices away from what it hangs off', () => {
    const placed = layout(household(10), Math.PI / 2)
    const hall = placed.get('item:1')!
    const up = angle(hall, placed.get('item:appliance')!)
    for (const p of placed.values()) if (p.parent?.key === 'item:1') expect(turn(angle(hall, p), up)).toBeGreaterThan(40)
  })

  it('makes a line between hubs as long as what hangs off them needs', () => {
    const few = layout(household(2), Math.PI / 2)
    const many = layout(household(14), Math.PI / 2)
    expect(distance(many.get('item:appliance')!, many.get('item:1')!)).toBeGreaterThan(distance(few.get('item:appliance')!, few.get('item:1')!))
  })

  it('keeps every two items apart, whatever their number', () => {
    for (const n of [0, 1, 5, 16]) {
      const placed = [...layout(household(n), Math.PI / 2).values()]
      for (const a of placed) for (const b of placed) if (a !== b) expect(distance(a, b)).toBeGreaterThan(40)
    }
  })

  it('sets a hub’s devices further out when one of their lines carries a badge, so it has room', () => {
    const plain = layout(household(3), Math.PI / 2)
    const badged = layout(household(3, -61), Math.PI / 2)
    const ring = (placed: Map<string, Placed>) => distance(placed.get('item:2')!, placed.get('device:phone')!)
    expect(ring(badged) - ring(plain)).toBeCloseTo(BADGE_ROOM)
  })
})

describe('items the owner placed', () => {
  it('sit where they were put, and what hangs off one is fanned round it there, away from what it hangs off', () => {
    const placed = layout(household(), 0, new Map([['item:1', { x: 0, y: -900 }], ['device:phone', { x: 700, y: 700 }]]))
    const hall = placed.get('item:1')!
    expect(hall).toMatchObject({ x: 0, y: -900 })
    expect(placed.get('device:phone')).toMatchObject({ x: 700, y: 700, parent: { key: 'item:2' } })
    for (const key of ['device:h0', 'device:h1', 'device:h2']) {
      expect(distance(hall, placed.get(key)!)).toBeLessThan(200)
      expect(placed.get(key)!.y).toBeLessThan(-800)
    }
  })

  it('are found under a hub that isn’t placed, and the router can be placed too', () => {
    const placed = layout(household(), 0, new Map([['item:appliance', { x: 300, y: 40 }], ['device:h1', { x: -500, y: 0 }]]))
    expect(placed.get('item:appliance')).toMatchObject({ x: 300, y: 40 })
    expect(placed.get('device:h1')).toMatchObject({ x: -500, y: 0, parent: { key: 'item:1' } })
    expect(placed.size).toBe(layout(household(), 0).size)
  })
})

describe('the focus', () => {
  const view = { w: 390, h: 640, centre: { x: 100, y: 50 }, zoom: 1 }

  it('draws what is at the centre at full size, in the middle of the screen', () => {
    expect(lens(view, { x: 100, y: 50 })).toEqual({ x: 195, y: 320, scale: 1 })
  })

  it('draws what is further out closer in and smaller, and never past the edge of the screen', () => {
    let last = lens(view, { x: 100, y: 50 })
    for (const d of [50, 100, 200, 400, 800, 1600, 10000]) {
      const at = lens(view, { x: 100 + d, y: 50 + d })
      expect(at.x).toBeGreaterThan(last.x)
      expect(at.scale).toBeLessThanOrEqual(last.scale)
      expect(at.x).toBeLessThan(view.w)
      expect(at.y).toBeLessThan(view.h)
      last = at
    }
    expect(last.scale).toBeLessThan(0.5)
  })

  it('zooms', () => {
    expect(lens({ ...view, zoom: 2 }, { x: 110, y: 50 })).toMatchObject({ x: expect.closeTo(215, 0), scale: expect.closeTo(2, 2) })
  })

  it('is off on a flat map, where an item is never too small to take hold of', () => {
    const flat = { w: 400, h: 800, centre: { x: 100, y: 0 }, zoom: 0.1, flat: true }
    expect(lens(flat, { x: 5100, y: -1000 })).toEqual({ x: 700, y: 300, scale: 0.5 })
  })
})

describe('the flat map', () => {
  const size = { w: 400, h: 700 }
  const items = [{ x: -300, y: 0 }, { x: 300, y: 100 }, { x: 0, y: 400 }]

  it('opens showing every item and floor plan, with room for the names, at the foot and at the top', () => {
    const corners = [{ x: -500, y: -200 }, { x: 350, y: 600 }]
    const view = { ...size, ...fit(items, corners, size, 80, 60), flat: true }
    for (const [points, room] of [[items, 40], [corners, 16]] as const) {
      for (const p of points.map((p) => lens(view, p))) {
        expect(p.x).toBeGreaterThanOrEqual(room - 0.01)
        expect(p.x).toBeLessThanOrEqual(size.w - room + 0.01)
        expect(p.y).toBeGreaterThanOrEqual(60 + room - 0.01)
        expect(p.y).toBeLessThanOrEqual(size.h - 80 - room + 0.01)
      }
    }
  })

  it('never opens larger than life', () => {
    expect(fit([{ x: 0, y: 0 }], [], size)).toEqual({ centre: { x: 0, y: 0 }, zoom: 1.2 })
  })

  it('draws items larger than the map is zoomed out, where they have the room', () => {
    const scale = (zoom: number, spacing?: number) => lens({ ...size, centre: { x: 0, y: 0 }, zoom, flat: true, spacing }, { x: 0, y: 0 }).scale
    expect(scale(0.4, 400)).toBe(0.7)
    expect(scale(0.4, 120)).toBeCloseTo(0.6)
    expect(scale(0.4, 80)).toBe(0.5)
    expect(scale(0.4)).toBe(0.5)
    expect(scale(0.9, 80)).toBe(0.9)
    expect(scale(2, 80)).toBe(1.2)
  })

  it('goes by the room most items have, not by two that are side by side', () => {
    const row = Array.from({ length: 10 }, (_, i) => ({ x: i * 100, y: 0 }))
    expect(spacing(row)).toBe(100)
    expect(spacing([...row, { x: 10, y: 0 }])).toBe(90)
  })
})
