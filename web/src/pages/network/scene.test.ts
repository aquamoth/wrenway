import { describe, expect, it } from 'vitest'
import { layout, type Pt } from './layout'
import { BADGE, deviceBoxes, dotted, hubLabel, placeBadge, scene, spread, type Box, type SceneInput } from './scene'
import { IFACE, shapeOf } from './shapes'
import type { Attach, Node } from './tree'

const ports = (n: number, wan?: number) => Array.from({ length: n }, (_, i) => ({ port: i + 1, wan: i + 1 === wan }))
const hub = (key: string, kind: Node['kind'], name: string, children: Attach[] = [], n = 8, wan?: number): Node => ({ key, id: key, kind, name, online: true, ports: ports(n, wan), children })
const device = (id: string, name = `device ${id}`): Node => ({ key: `device:${id}`, id, kind: 'device', name, online: true, group: 'home', ports: [], children: [] })
const on = (port: number | undefined, item: Node, extra: Partial<Attach> = {}): Attach => ({ port, wifi: false, item, ...extra })

/** The router (WAN on port 2 of 5), a desktop on port 1, and the hall switch on port 3 by its port 8, with a printer on its port 5 and a laptop on its port 6 over a slow cable. */
function household(extra: Attach[] = []): Node {
  const hall = hub('item:1', 'switch', 'Hall switch', [on(5, device('printer', 'printer')), on(6, device('laptop', 'laptop'), { speed: 100, slow: true, attention: true })])
  return hub('item:appliance', 'appliance', 'Router', [on(1, device('desktop', 'desktop')), on(3, hall, { uplink: 8 }), ...extra], 5, 2)
}

/** The scene with `selected` in the centre of a phone's screen, everything where it settles. */
function drawn(root: Node, selected = 'item:appliance', w = 390): ReturnType<typeof scene> {
  const placed = layout(root, Math.PI / 2)
  const at = new Map<string, Pt>([...placed].map(([key, p]) => [key, { x: p.x, y: p.y }]))
  const centre = at.get(selected)!
  const input: SceneInput = { placed, at, view: { w, h: 640, centre, zoom: 1 }, selected, mark: (n) => (n.kind === 'device' ? { group: 'home', text: 'Home' } : undefined) }
  return scene(input)
}

const deg = (rad: number) => (rad * 180) / Math.PI
const within = (r: Box, o: Box) => r.x0 < o.x1 && o.x0 < r.x1 && r.y0 < o.y1 && o.y0 < r.y1

describe('interfaces', () => {
  it('have one on the router for each phone on its USB, and one for the Internet that comes over a phone', () => {
    const phone = (n: number): Attach => ({ usb: 100 + n, wifi: false, attention: n === 1, item: { ...device(String(n)), kind: 'phone' } })
    const root = { ...household([phone(1), phone(2)]), ports: ports(5), internet: { via: 'Example phone', usb: 103 } }
    const s = drawn(root)
    const { ifaces, at } = s.hubs.find((h) => h.placed.node === root)!
    expect(ifaces.filter((f) => f.usb).map((f) => [f.port, f.attention]).sort()).toEqual([[101, true], [102, false], [103, false]])
    expect(ifaces.filter((f) => !f.usb).map((f) => f.port).sort()).toEqual([1, 3])
    // Each line ends at its own.
    for (const [key, port] of [['device:1', 101], ['device:2', 102], ['internet', 103]] as const) {
      const { from } = s.lines.find((l) => l.key === key)!
      const iface = ifaces.find((f) => f.port === port)!
      expect(Math.hypot(from.x - at.x - iface.x * at.scale, from.y - at.y - iface.y * at.scale)).toBeLessThan(0.01)
    }
  })

  it('nudges two interfaces that would collide apart, each by as little as it can, and leaves the rest', () => {
    const gap = 0.3
    const out = spread(
      [
        { port: 1, angle: 1 },
        { port: 2, angle: 1.1 },
        { port: 3, angle: 3 },
      ],
      gap,
    )
    expect(out.get(2)! - out.get(1)!).toBeCloseTo(gap)
    expect((out.get(1)! + out.get(2)!) / 2).toBeCloseTo(1.05)
    expect(out.get(3)).toBe(3)
  })

  it('spaces them evenly round the rim where they can’t all keep the gap', () => {
    const out = spread(
      Array.from({ length: 4 }, (_, i) => ({ port: i + 1, angle: 0 })),
      2,
    )
    const sorted = [...out.values()].sort((a, b) => a - b)
    for (let i = 1; i < 4; i++) expect(sorted[i] - sorted[i - 1]).toBeCloseTo(Math.PI / 2)
  })

  it('puts one on a hub’s rim for each port in use, facing what it leads to, and none on an unused port', () => {
    const s = drawn(household())
    const router = s.hubs.find((h) => h.placed.node.key === 'item:appliance')!
    expect(router.ifaces.map((f) => f.port).sort()).toEqual([1, 2, 3])
    const hall = s.hubs.find((h) => h.placed.node.key === 'item:1')!
    expect(hall.ifaces.map((f) => f.port).sort()).toEqual([5, 6, 8])
    const r = router.shape.round!
    for (const f of router.ifaces) expect(Math.hypot(f.x, f.y)).toBeCloseTo(r)
    // Port 3 faces the hall switch, and the line to it leaves from there.
    const toHall = s.lines.find((l) => l.key === 'item:1')!
    const port3 = router.ifaces.find((f) => f.port === 3)!
    const facing = Math.atan2(hall.at.y - router.at.y, hall.at.x - router.at.x)
    expect(Math.abs(deg(Math.atan2(port3.y, port3.x) - facing))).toBeLessThan(15)
    expect(toHall.from.x).toBeCloseTo(router.at.x + port3.x * router.at.scale)
    expect(toHall.from.y).toBeCloseTo(router.at.y + port3.y * router.at.scale)
  })

  it('colours a port with an open anomaly orange, through its interface, and its line', () => {
    const s = drawn(household(), 'item:1')
    const hall = s.hubs.find((h) => h.placed.node.key === 'item:1')!
    expect(hall.ifaces.filter((f) => f.attention).map((f) => f.port)).toEqual([6])
    expect(s.lines.find((l) => l.key === 'device:laptop')!.stroke).toBe('#f97316')
  })

  it('greys the line to a switch or an access point that waits for trust, but not a device’s behind it', () => {
    const ap = { ...hub('item:2', 'access_point', 'Attic AP', [{ wifi: true, signal: -60, item: device('phone', 'phone') }], 1), dim: true }
    const s = drawn(household([on(4, ap, { uplink: 1 })]), 'item:2')
    expect(s.lines.find((l) => l.key === 'item:2')!.greyed).toBe(true)
    expect(s.lines.find((l) => l.key === 'device:phone')!.greyed).toBe(false)
    expect(s.lines.find((l) => l.key === 'item:1')!.greyed).toBe(false)
  })

  it('ends a line with no port, such as Wi-Fi, on the rim facing it', () => {
    const ap = hub('item:2', 'access_point', 'Attic AP', [{ wifi: true, signal: -60, item: device('phone', 'phone') }], 1)
    const s = drawn(household([on(4, ap, { uplink: 1 })]), 'item:2')
    const drawnAp = s.hubs.find((h) => h.placed.node.key === 'item:2')!
    expect(drawnAp.ifaces.map((f) => f.port)).toEqual([1])
    const wifi = s.lines.find((l) => l.key === 'device:phone')!
    expect(Math.hypot(wifi.from.x - drawnAp.at.x, wifi.from.y - drawnAp.at.y)).toBeCloseTo(shapeOf(ap, false).round! * drawnAp.at.scale)
    expect(wifi.stroke).toBe('#38bdf8')
  })

  it('draws an extender’s Wi-Fi line from rim to rim, light blue with its signal, and no interface at either end', () => {
    const extender = hub('item:9', 'access_point', 'Hallway extender', [{ wifi: true, signal: -58, item: device('reader', 'e-reader') }], 2)
    const ap = hub('item:2', 'access_point', 'Living room AP', [{ wifi: true, signal: -67, item: extender }], 1)
    const s = drawn(household([on(4, ap, { uplink: 1 })]), 'item:2')
    const [drawnAp, drawnExtender] = ['item:2', 'item:9'].map((key) => s.hubs.find((h) => h.placed.node.key === key)!)
    expect(drawnAp.ifaces.map((f) => f.port), 'only its cable to the router').toEqual([1])
    expect(drawnExtender.ifaces).toEqual([])
    const line = s.lines.find((l) => l.key === 'item:9')!
    expect(line.stroke).toBe('#38bdf8')
    expect(Math.hypot(line.from.x - drawnAp.at.x, line.from.y - drawnAp.at.y)).toBeCloseTo(drawnAp.shape.round! * drawnAp.at.scale)
    expect(Math.hypot(line.to.x - drawnExtender.at.x, line.to.y - drawnExtender.at.y)).toBeCloseTo(drawnExtender.shape.round! * drawnExtender.at.scale)
    expect(s.badges.get('item:9')?.signal).toBe(-67)
  })
})

describe('badges', () => {
  const box = (x: number, y: number, r = 10): Box => ({ x0: x - r, x1: x + r, y0: y - r, y1: y + r })

  it('go on the first free stretch of their line, from the item at its end outwards', () => {
    const rect = placeBadge({ x: 200, y: 0 }, { x: 0, y: 0 }, { w: 10, h: 5 }, [box(0, 0, 20), box(35, 0, 5)])!
    // Clear of the item at 0,0 (20 out) and of what sits at 35 (30 to 40): 20 wide, it fits between neither, so past the second.
    expect(rect.x0).toBeGreaterThanOrEqual(40)
    expect(rect.x0).toBeLessThan(42)
  })

  it('are left out where the line has no free stretch', () => {
    expect(placeBadge({ x: 40, y: 0 }, { x: 0, y: 0 }, { w: 10, h: 5 }, [box(0, 0, 20), box(40, 0, 20)])).toBeUndefined()
  })

  it('never touch an item’s name or group mark, and a Wi-Fi device’s signal and a slow cable’s speed are on their lines', () => {
    const ap = hub('item:2', 'access_point', 'Attic AP', [{ wifi: true, signal: -60, item: device('phone', 'phone') }, { wifi: true, signal: -75, item: device('tablet', 'tablet') }], 1)
    for (const selected of ['item:2', 'item:1']) {
      const s = drawn(household([on(4, ap, { uplink: 1 })]), selected)
      const labels = s.devices.flatMap((d) => deviceBoxes(d.placed.node, d.labels, { group: 'home', text: 'Home' }).map((b) => ({ x0: d.at.x + b.x0 * d.at.scale, x1: d.at.x + b.x1 * d.at.scale, y0: d.at.y + b.y0 * d.at.scale, y1: d.at.y + b.y1 * d.at.scale })))
      for (const [, b] of s.badges) {
        const size = b.signal !== undefined ? BADGE.signal : BADGE.speed
        const rect = { x0: b.x - size.w * b.k, x1: b.x + size.w * b.k, y0: b.y - size.h * b.k, y1: b.y + size.h * b.k }
        for (const l of labels) expect(within(rect, l)).toBe(false)
      }
    }
    const s = drawn(household([on(4, ap, { uplink: 1 })]), 'item:2')
    expect(s.badges.get('device:phone')).toMatchObject({ signal: -60 })
    const t = drawn(household([on(4, ap, { uplink: 1 })]), 'item:1')
    expect(t.badges.get('device:laptop')).toMatchObject({ speed: 100 })
    // On its line: between its ends.
    const line = t.lines.find((l) => l.key === 'device:laptop')!
    const b = t.badges.get('device:laptop')!
    const cross = (line.from.x - line.to.x) * (b.y - line.to.y) - (line.from.y - line.to.y) * (b.x - line.to.x)
    expect(Math.abs(cross) / Math.hypot(line.from.x - line.to.x, line.from.y - line.to.y)).toBeLessThan(1)
  })
})

describe('labels', () => {
  it('name an inferred switch by how many devices are behind it, with no dot, and any other hub by its name', () => {
    const inferred = hub('item:inferred-appliance-3', 'inferred_switch', 'Inferred switch on port 3', [on(undefined, device('a')), on(undefined, device('b'))], 0)
    expect(hubLabel(inferred)).toBe('2 devices')
    expect(hubLabel({ ...inferred, children: inferred.children.slice(1) })).toBe('1 device')
    expect(dotted(inferred)).toBe(false)
    const router = household()
    expect(hubLabel(router)).toBe('Router')
    expect(dotted(router)).toBe(true)
  })

  it('show the selected hub’s name whatever its size, and leave out the names of what is drawn small', () => {
    const many = hub(
      'item:1',
      'switch',
      'Hall switch',
      Array.from({ length: 16 }, (_, i) => on(i + 1, device(`d${i}`))),
      16,
    )
    const far = hub('item:3', 'switch', 'Far switch', [on(1, many, { uplink: 16 })])
    const s = drawn(hub('item:appliance', 'appliance', 'Router', [on(3, far, { uplink: 8 })], 5, 2))
    expect(s.hubs.find((h) => h.selected)?.labels).toBe(true)
    expect(s.devices.some((d) => !d.labels)).toBe(true)
    for (const d of s.devices) expect(d.labels).toBe(d.at.scale >= 0.5)
  })

  it('draws an interface circle the size it is, on the rim', () => {
    const s = drawn(household())
    const router = s.hubs.find((h) => h.placed.node.key === 'item:appliance')!
    const sorted = router.ifaces.map((f) => Math.atan2(f.y, f.x)).sort((a, b) => a - b)
    for (let i = 1; i < sorted.length; i++) expect((sorted[i] - sorted[i - 1]) * router.shape.round!).toBeGreaterThanOrEqual(2 * IFACE)
  })
})


describe('a device on the network in several places at once (#256)', () => {
  it('is drawn once, with a line from each place: a cable to the port, and Wi-Fi from the access point with its signal', () => {
    const ap = hub('item:ap', 'access_point', 'Attic AP', [], 1)
    const desktop = device('desktop', 'desktop')
    const root = hub('item:appliance', 'appliance', 'Router', [on(1, desktop, { speed: 1000 }), on(4, ap)], 5, 2)
    desktop.elsewhere = [{ parent: ap, attach: { wifi: true, signal: -60, item: desktop } }]
    const s = drawn(root)

    expect(s.devices.filter((d) => d.placed.node.key === 'device:desktop')).toHaveLength(1)
    const lines = s.lines.filter((l) => l.attach.item === desktop)
    expect(lines.map((l) => l.key)).toEqual(['device:desktop', 'device:desktop@item:ap'])
    const [cable, wifi] = lines
    expect(cable.stroke).not.toBe(wifi.stroke)
    expect(wifi.to).toEqual(s.devices.find((d) => d.placed.node.key === 'device:desktop')!.at)
    expect(s.badges.get('device:desktop@item:ap')?.signal).toBe(-60)
  })
})
