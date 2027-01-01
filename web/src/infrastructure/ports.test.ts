import { describe, expect, it } from 'vitest'
import type { Anomaly, Device, Infrastructure, Schemas } from '../api/client'
import { firstPort, hasPanel, portsOf, usageText, type Live } from './ports'

// The household of the network map's tests: the router with the Internet on port 1, a desktop alone on
// port 2, the hall switch on port 3 (its port 8), an inferred switch on port 4 with a laptop and a
// virtual machine behind it; on the hall switch, the attic access point on port 5 (its port 1) and a
// printer on port 2, with a slow cable; an old tablet in Untrusted, offline, last heard on port 6.

type Port = Schemas['Port']
const infra = (id: string, kind: Infrastructure['spec']['kind'], name: string, ports: Partial<Port>[] = []): Infrastructure => ({
  id,
  spec: { poe_off: [], kind, name, trusted: kind === 'switch' || kind === 'access_point' ? true : null, black_hole: null },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online: true, model: null, ports: ports.map((p) => ({ port: 1, wan: false, wifi: false, ...p })) },
})
const numbered = (n: number, extra: Record<number, Partial<Port>> = {}) => Array.from({ length: n }, (_, i) => ({ port: i + 1, ...extra[i + 1] }))
const link = (near: [string, number | null], far: [string, number | null], speed?: number): Schemas['Link'] => ({
  id: `${near[0]}:${near[1]}`,
  status: { ends: [{ item: near[0], port: near[1] }, { item: far[0], port: far[1] }], source: 'lldp', speed_mbps: speed ?? null },
})
const device = (id: string, name: string, at: [string, number | null], extra: { shown?: boolean; online?: boolean; group?: string; speed?: number } = {}): Device => ({
  id,
  spec: { name, group: extra.group ?? 'home', paused: false },
  status: {
    dhcp_server: false,
    old_ip: false,
    shown: extra.shown ?? true,
    online: extra.online ?? true,
    first_seen: '2030-01-07T21:00:00Z',
    last_seen: '2030-01-07T21:00:00Z',
    hardware_addresses: [`02:00:00:00:00:0${id}`],
    this_device: false,
    attachment_point: { item: at[0], port: at[1] },
    attachment_points: [{ at: { item: at[0], port: at[1] }, separation: 'weak', unknown: false, link_speed_mbps: extra.speed ?? null }],
    link_speed_mbps: extra.speed ?? null,
  },
})
const anomaly = (item: string, port: number | null, why: string, accepted = false): Anomaly => ({
  id: `${item}:${port}`,
  spec: { accepted },
  status: { kind: 'slow_cable', on: { item, port }, why },
})

const router = infra('appliance', 'appliance', 'Router', numbered(6, { 1: { wan: true, speed_mbps: 1000 }, 2: { speed_mbps: 1000 }, 3: { speed_mbps: 2500 } }))
const hall = infra('1', 'switch', 'Hall switch', numbered(8, { 2: { speed_mbps: 100 } }))
const attic = infra('2', 'access_point', 'Attic AP', [{ port: 1 }, { port: 2, wifi: true }])
const inferred = infra('inferred-appliance-4', 'inferred_switch', 'Inferred switch on port 4')
const live: Live = {
  infrastructure: [router, hall, attic, inferred],
  links: [link(['appliance', 3], ['1', 8], 2500), link(['appliance', 4], ['inferred-appliance-4', null], 1000), link(['1', 5], ['2', 1])],
  devices: [
    device('1', 'desktop', ['appliance', 2], { speed: 1000 }),
    device('2', 'laptop', ['inferred-appliance-4', null]),
    device('3', 'build-vm', ['inferred-appliance-4', null], { online: false }),
    device('4', 'printer', ['1', 2], { speed: 100 }),
    device('5', 'old tablet', ['appliance', 6], { online: false, group: 'untrusted', shown: false }),
  ],
  anomalies: [anomaly('1', 2, 'Port 2 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.'), anomaly('1', 3, 'Accepted long ago.', true)],
}

describe('a hub’s ports, for its port panel', () => {
  it('says what is on each of the router’s ports: the Internet, a device, a switch at its port, an inferred switch by its devices, or nothing', () => {
    const ports = portsOf(router, live)
    expect(ports.map((p) => p.port)).toEqual([1, 2, 3, 4, 5, 6])
    expect(ports[0]).toMatchObject({ port: 1, wan: true, far: { kind: 'internet' }, speed: 1000, up: false })
    expect(ports[1]).toMatchObject({ far: { kind: 'device', id: '1', name: 'desktop' }, speed: 1000 })
    expect(ports[2]).toMatchObject({ far: { kind: 'item', id: '1', name: 'Hall switch', port: 8 }, speed: 2500 })
    // Named as the map names it, by how many devices are behind it, offline ones too.
    expect(ports[3]).toMatchObject({ far: { kind: 'item', id: 'inferred-appliance-4', name: '2 devices' }, speed: 1000 })
    expect(ports[4].far).toBeUndefined()
    // A device in Untrusted that is offline is hidden everywhere, so its port is free.
    expect(ports[5].far).toBeUndefined()
  })

  it('has a link where its item says so, whatever belongs on it', () => {
    const own = (ports: Record<number, Partial<Port>>) => portsOf(infra('appliance', 'appliance', 'Router', numbered(6, ports)), live)
    const pulled = own({ 1: { wan: true, connected: false }, 2: { connected: false }, 3: { connected: false }, 5: { connected: false }, 6: { connected: true } })
    expect(pulled.map((p) => p.linked)).toEqual([false, false, false, true, false, true])
    // What belongs on it is still named, but for a free port there is nothing to miss.
    expect(pulled.map((p) => p.unplugged)).toEqual([true, true, true, false, false, false])
    expect(pulled[2]).toMatchObject({ far: { name: 'Hall switch' } })
    expect(pulled[2].speed).toBeUndefined()
  })

  it('has a link while what is on it is online, where its item doesn’t say', () => {
    const quiet = { ...live, links: live.links.map((l) => ({ ...l, status: { ...l.status, speed_mbps: null } })), devices: [device('1', 'desktop', ['appliance', 2], { online: false })], infrastructure: [router, { ...hall, status: { ...hall.status, online: false } }, inferred] }
    const ports = portsOf(infra('appliance', 'appliance', 'Router', numbered(6, { 1: { wan: true } })), quiet)
    expect(ports.map((p) => p.linked)).toEqual([true, false, false, true, false, false])
    expect(ports.some((p) => p.unplugged)).toBe(false)
  })

  it('names the end of a switch’s link toward the router, and an anomaly on one of its ports that nobody accepted', () => {
    const ports = portsOf(hall, live)
    expect(ports).toHaveLength(8)
    expect(ports[7]).toMatchObject({ port: 8, up: true, far: { kind: 'item', id: 'appliance', name: 'Router', port: 3 }, speed: 2500 })
    expect(ports[4]).toMatchObject({ far: { kind: 'item', id: '2', name: 'Attic AP', port: 1 } })
    expect(ports[1]).toMatchObject({ far: { kind: 'device', name: 'printer' }, speed: 100, anomaly: 'Port 2 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.' })
    expect(ports[2].anomaly).toBeUndefined()
  })

  it('has the anomaly on the far end of its link toward the router on that port too, as its sheet shows its own cable’s', () => {
    const slow = anomaly('appliance', 3, 'Port 3 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.')
    expect(portsOf(hall, { ...live, anomalies: [slow] })[7].anomaly).toBe(slow.status.why)
    // Not the other way: the router's port 3 is its own.
    expect(portsOf(router, { ...live, anomalies: [anomaly('1', 8, 'Port 8 isn’t set up as the steps say.')] })[2].anomaly).toBeUndefined()
  })

  it('leaves out an access point’s radio, and has no port for a link whose port is unknown', () => {
    expect(portsOf(attic, live).map((p) => p.port)).toEqual([1])
    expect(portsOf(attic, live)[0]).toMatchObject({ up: true, far: { kind: 'item', id: '1', port: 5 } })
    expect(portsOf(hall, { ...live, links: [link(['appliance', 3], ['1', null])] }).some((p) => p.up)).toBe(false)
  })

  it('names the far end alone where its port is unknown', () => {
    const ports = portsOf(hall, { ...live, links: [link(['appliance', null], ['1', 8])] })
    expect(ports[7].far).toEqual({ kind: 'item', id: 'appliance', name: 'Router' })
  })
})

describe('which port a hub’s panel opens on', () => {
  it('opens on the link toward the router, the router’s on the Internet', () => {
    expect(firstPort(portsOf(hall, live))).toBe(8)
    expect(firstPort(portsOf(router, live))).toBe(1)
  })

  it('opens on the first port in use where it has neither, and on the first port where nothing is in use', () => {
    const lone = infra('3', 'switch', 'Shed switch', numbered(4))
    expect(firstPort(portsOf(lone, { ...live, devices: [device('6', 'lamp', ['3', 3])] }))).toBe(3)
    expect(firstPort(portsOf(lone, live))).toBe(1)
    expect(firstPort([])).toBeUndefined()
  })
})

describe('which sheets have a port panel', () => {
  it('the router’s, and a switch’s or an access point’s with more than one port for a cable', () => {
    expect(hasPanel(router)).toBe(true)
    expect(hasPanel(hall)).toBe(true)
    expect(hasPanel(attic)).toBe(false)
    expect(hasPanel(infra('5', 'access_point', 'Big AP', numbered(2)))).toBe(true)
    expect(hasPanel(inferred)).toBe(false)
    // A switch the router hasn't read lists no ports yet.
    expect(hasPanel(infra('6', 'switch', 'New switch'))).toBe(false)
  })
})

describe('how much of its link a port uses, in the line under the panel', () => {
  it('is its busier direction over its speed, in Mbit/s', () => {
    expect(usageText(1000, { in_bps: 37_200_000, out_bps: 2_000_000 })).toBe('37 / 1000 Mbit/s')
    expect(usageText(100, { in_bps: 400_000, out_bps: 3_240_000 })).toBe('3.2 / 100 Mbit/s')
    expect(usageText(1000, { in_bps: 0, out_bps: 0 })).toBe('0 / 1000 Mbit/s')
  })
  it('is as precise as it is small', () => {
    expect(usageText(1000, { in_bps: 31_459, out_bps: 19_360 })).toBe('0.03 / 1000 Mbit/s')
    expect(usageText(1000, { in_bps: 370, out_bps: 1712 })).toBe('<0.01 / 1000 Mbit/s')
  })
  it('is its speed alone while its traffic isn’t known, and its traffic alone while its speed isn’t', () => {
    expect(usageText(1000)).toBe('1 Gbit/s')
    expect(usageText(undefined, { in_bps: 12_400_000, out_bps: 0 })).toBe('12 Mbit/s')
    expect(usageText()).toBeUndefined()
    expect(usageText(undefined, { in_bps: 0, out_bps: 0 }), 'a free port').toBeUndefined()
  })
  it('is in MB/s where the device is set so, the link’s speed too', () => {
    expect(usageText(1000, { in_bps: 37_200_000, out_bps: 0 }, 'MB/s')).toBe('4.7 / 125 MB/s')
    expect(usageText(100, { in_bps: 96_000_000, out_bps: 0 }, 'MB/s')).toBe('12 / 12.5 MB/s')
    expect(usageText(1000, undefined, 'MB/s')).toBe('1 Gbit/s')
  })
})
