import { describe, expect, it } from 'vitest'
import { ATTENTION, BLUE, CABLE, cablePorts, isNumbered, GREEN, IFACE, lineColour, lineWidth, portsInUse, RED, shapeOf, WIFI } from './shapes'
import { INTERNET } from './layout'
import type { Attach, Node } from './tree'

const node: Node = { key: 'device:1', id: '1', kind: 'device', name: 'phone', online: true, ports: [], children: [] }
const ports = (n: number, wan?: number) => Array.from({ length: n }, (_, i) => ({ port: i + 1, wan: i + 1 === wan }))

describe('a line', () => {
  it('runs solid light blue from an access point to a Wi-Fi device, and grey on a cable', () => {
    expect(lineColour({ wifi: true, signal: -48, item: node })).toBe(WIFI)
    expect(lineColour({ wifi: false, port: 2, item: node })).toBe(CABLE)
  })

  it('is green to the internet connection in use, red to one with no internet, and blue to one that waits', () => {
    const over = (inUse: boolean, broken: boolean) => lineColour({ wifi: false, port: 1, item: { ...INTERNET, connection: { inUse, broken } } })
    expect([over(true, false), over(false, true), over(false, false), lineColour({ wifi: false, port: 1, item: INTERNET })]).toEqual([GREEN, RED, BLUE, BLUE])
  })

  it('is red to an internet connection that has none, whatever else needs attention there', () => {
    expect(lineColour({ wifi: false, port: 1, down: true, attention: true, item: INTERNET })).toBe(RED)
  })

  it('is orange where an open anomaly is, Wi-Fi or not', () => {
    expect(lineColour({ wifi: true, attention: true, item: node })).toBe(ATTENTION)
    expect(lineColour({ wifi: false, port: 2, attention: true, item: node })).toBe(ATTENTION)
  })

  it('is as thick as the speed its cable runs at', () => {
    const at = (speed?: number): Attach => ({ wifi: false, speed, item: node })
    const widths = [100, 1000, 2500, 10000].map((s) => lineWidth(at(s)))
    expect(widths).toEqual([...widths].sort((a, b) => a - b))
    expect(new Set(widths).size).toBe(4)
    expect(lineWidth({ wifi: true })).toBeLessThan(lineWidth(at(1000)))
  })
})

describe('a hub', () => {
  it('is round, and grows so an interface for each port in use spaces out round its rim', () => {
    const device = (port: number): Attach => ({ port, wifi: false, item: node })
    const small: Node = { key: 'item:1', id: '1', kind: 'switch', name: 'Hall switch', online: true, ports: ports(16), children: [device(1)] }
    const big: Node = { ...small, children: Array.from({ length: 15 }, (_, i) => device(i + 1)) }
    expect(portsInUse(small, false)).toBe(2)
    expect(portsInUse(big, false)).toBe(16)
    const r = shapeOf(big, false).round!
    expect(shapeOf(small, false).round).toBeLessThan(r)
    expect((2 * Math.PI * r) / 16).toBeGreaterThan(2 * IFACE)
  })

  it('counts an access point’s cable ports, not its radio: one only, its interface has no number', () => {
    const ap: Node = { key: 'item:2', id: '2', kind: 'access_point', name: 'Attic AP', online: true, ports: [{ port: 1, wan: false }, { port: 2, wan: false, wifi: true }], children: [] }
    expect(cablePorts(ap)).toBe(1)
    expect(isNumbered(ap)).toBe(false)
  })

  it('numbers the interfaces of a switch that lists no ports, since it hasn’t answered', () => {
    const silent: Node = { key: 'item:1', id: '1', kind: 'switch', name: 'Hall switch', online: false, ports: [], children: [] }
    expect(isNumbered(silent)).toBe(true)
    expect(isNumbered({ ...silent, ports: ports(1) })).toBe(false)
  })

  it('counts the router’s WAN as a port in use, and no uplink', () => {
    const router: Node = { key: 'item:appliance', id: 'appliance', kind: 'appliance', name: 'Router', online: true, ports: ports(4, 2), children: [] }
    expect(portsInUse(router, true)).toBe(1)
    expect(portsInUse({ ...router, ports: ports(4) }, true)).toBe(0)
  })
})
