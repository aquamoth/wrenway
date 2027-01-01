import { describe, expect, it } from 'vitest'
import type { Anomaly, Device, Infrastructure, Wan } from '../../api/client'
import { EVERY_DEVICE, filtersOn, itemNode, ONLINE_ONLY, tree, type Attach, type Link, type Node } from './tree'

// A household, as the appliance lists it: the router with a desktop alone on port 2, the hall switch
// (reported) on port 3, an inferred switch on port 4 with a laptop behind it, the attic access point
// on port 5 of the hall switch with a phone on its Wi-Fi, a printer on port 2 of the hall switch, a
// shed switch the owner trusted that no link reaches, a switch the router found that nobody trusted yet, and a tablet not heard
// on any port since the box restarted.

const infra = (id: string, kind: Infrastructure['spec']['kind'], name: string, extra: Partial<Infrastructure['spec']> = {}, ports: number[] = []): Infrastructure => ({
  id,
  spec: { poe_off: [], kind, name, trusted: kind === 'switch' || kind === 'access_point' ? true : null, black_hole: null, ...extra },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online: true, model: null, ports: ports.map((port) => ({ port, wan: id === 'appliance' && port === 1, wifi: false })) },
})
const link = (near: [string, number | null], far: [string, number | null], speed?: number): Link => ({
  id: `${near[0]}:${near[1]}`,
  status: { ends: [{ item: near[0], port: near[1] }, { item: far[0], port: far[1] }], source: 'lldp', speed_mbps: speed ?? null },
})
const device = (id: string, name: string, group: string, online: boolean, at?: [string, number | null], shown = true): Device => ({
  id,
  spec: { name, group, paused: false },
  status: {
    dhcp_server: false,
    old_ip: false,
    shown,
    online,
    first_seen: '2030-01-07T21:00:00Z',
    last_seen: '2030-01-07T21:00:00Z',
    hardware_addresses: [`02:00:00:00:00:0${id}`],
    this_device: false,
    attachment_point: at ? { item: at[0], port: at[1] } : null,
    attachment_points: at ? [{ at: { item: at[0], port: at[1] }, separation: 'weak', unknown: false, link_speed_mbps: at[0] === 'appliance' ? 1000 : null, signal_dbm: at[0] === '2' ? -67 : null }] : [],
    link_speed_mbps: at?.[0] === 'appliance' ? 1000 : null,
    signal_dbm: at?.[0] === '2' ? -67 : null,
  },
})

const infrastructure = [
  infra('1', 'switch', 'Hall switch', {}, [1, 2, 3, 4, 5, 6, 7, 8]),
  infra('2', 'access_point', 'Attic AP'),
  infra('3', 'switch', 'Shed switch'),
  infra('4', 'switch', 'Spare switch', { trusted: false }),
  infra('appliance', 'appliance', 'Router', {}, [1, 2, 3, 4, 5]),
  infra('inferred-appliance-4', 'inferred_switch', 'Inferred switch on port 4'),
]
const links = [link(['appliance', 3], ['1', 8], 1000), link(['appliance', 4], ['inferred-appliance-4', null], 100), link(['1', 5], ['2', 1])]
const devices = [
  device('1', 'desktop', 'home', true, ['appliance', 2]),
  device('2', 'laptop', 'home', false, ['inferred-appliance-4', null]),
  device('3', 'phone', 'visitors', true, ['2', null]),
  device('4', 'printer', 'untrusted', true, ['1', 2]),
  device('5', 'tablet', 'home', false),
]

/** Each item's children as `name@port`, `name~` on Wi-Fi, `name` on no port. */
const shape = (node: Node): Record<string, string[]> => {
  const out: Record<string, string[]> = {}
  for (const { node: n } of index(node).values()) if (n.children.length) out[n.name] = n.children.map((a) => `${a.item.name}${a.wifi ? '~' : a.port !== undefined ? `@${a.port}` : ''}`)
  return out
}

/** Every item of the tree by key, with what it hangs off: its parent and how. */
function index(root: Node): Map<string, { node: Node; up?: { parent: Node; attach: Attach } }> {
  const all = new Map<string, { node: Node; up?: { parent: Node; attach: Attach } }>([[root.key, { node: root }]])
  const walk = (parent: Node) => {
    for (const attach of parent.children) {
      all.set(attach.item.key, { node: attach.item, up: { parent, attach } })
      walk(attach.item)
    }
  }
  walk(root)
  return all
}

/** The way from the router down to an item, both included. */
function pathTo(all: ReturnType<typeof index>, key: string): Node[] {
  const path: Node[] = []
  for (let at = all.get(key); at; at = at.up && all.get(at.up.parent.key)) path.unshift(at.node)
  return path
}

describe('the map’s tree', () => {
  it('hangs each item off its link’s nearer end and each device off its attachment point, in port order', () => {
    const root = tree(infrastructure, links, devices, EVERY_DEVICE)!
    expect(shape(root)).toEqual({
      Router: ['desktop@2', 'Hall switch@3', 'Inferred switch on port 4@4', 'Shed switch', 'Spare switch', 'tablet'],
      'Hall switch': ['printer@2', 'Attic AP@5'],
      'Attic AP': ['phone~'],
      'Inferred switch on port 4': ['laptop'],
    })
    const all = index(root)
    const hall = all.get('item:1')!
    expect(hall.up?.attach).toMatchObject({ port: 3, uplink: 8, speed: 1000 })
    expect(pathTo(all, 'device:3').map((n) => n.name)).toEqual(['Router', 'Hall switch', 'Attic AP', 'phone'])
    expect(all.get('device:3')?.up?.attach).toMatchObject({ wifi: true, signal: -67 })
    expect(all.get('device:1')?.up?.attach.signal).toBeUndefined()
    // A device and an item of infrastructure may share an id; the tree tells them apart.
    expect(all.get('device:1')?.node.name).toBe('desktop')
    expect(all.get('item:1')?.node.name).toBe('Hall switch')
  })

  it('hangs a device on the router with no port on the router’s own Wi-Fi, and one it can’t place on no port', () => {
    const onWifi = device('6', 'watch', 'home', true, ['appliance', null])
    const all = index(tree(infrastructure, links, [...devices, onWifi], EVERY_DEVICE)!)
    expect(all.get('device:6')?.up).toMatchObject({ parent: { name: 'Router' }, attach: { wifi: true, unknown: false } })
    expect(all.get('device:6')?.up?.attach.port).toBeUndefined()
    expect(all.get('device:5')?.up?.attach).toMatchObject({ wifi: false, unknown: true })
  })

  it('hangs what is behind a switch no link reaches off that switch, which hangs off the router with a question mark', () => {
    const behind = device('6', 'laptop', 'home', true, ['1', 8])
    const all = index(tree(infrastructure, links.filter((l) => l.status.ends[1].item !== '1'), [behind], EVERY_DEVICE)!)
    expect(all.get('item:1')?.up).toMatchObject({ parent: { name: 'Router' }, attach: { unknown: true } })
    expect(all.get('item:2')?.up?.parent.name).toBe('Hall switch')
    expect(all.get('device:6')?.up).toMatchObject({ parent: { name: 'Hall switch' }, attach: { port: 8, wifi: false, unknown: false } })
  })

  it('draws no Wi-Fi to a device the appliance only puts at an access point since it can’t tell where it is', () => {
    const lost = device('6', 'laptop', 'home', true, ['2', null])
    lost.status.attachment_points[0].unknown = true
    lost.status.attachment_points[0].signal_dbm = null
    const all = index(tree(infrastructure, links, [...devices, lost], EVERY_DEVICE)!)
    expect(all.get('device:6')?.up).toMatchObject({ parent: { name: 'Attic AP' }, attach: { wifi: false, unknown: true } })
    expect(all.get('device:3')?.up?.attach).toMatchObject({ wifi: true, unknown: false })
  })

  it('draws only online devices, as it does at first, and hides an access group’s, but keeps every switch and access point', () => {
    const online = tree(infrastructure, links, devices, ONLINE_ONLY)!
    expect(shape(online)).toEqual({ Router: ['desktop@2', 'Hall switch@3', 'Inferred switch on port 4@4', 'Shed switch', 'Spare switch'], 'Hall switch': ['printer@2', 'Attic AP@5'], 'Attic AP': ['phone~'] })
    const noHome = tree(infrastructure, links, devices, { show: 'all', hidden: new Set(['home']) })!
    expect(shape(noHome)).toEqual({ Router: ['Hall switch@3', 'Inferred switch on port 4@4', 'Shed switch', 'Spare switch'], 'Hall switch': ['printer@2', 'Attic AP@5'], 'Attic AP': ['phone~'] })
  })

  it('says a filter is on once it draws more than the online devices or hides a group, and not once it is back', () => {
    expect(filtersOn(ONLINE_ONLY)).toBe(false)
    expect(filtersOn({ show: 'online', hidden: new Set() })).toBe(false)
    expect(filtersOn(EVERY_DEVICE)).toBe(true)
    expect(filtersOn({ show: 'online', hidden: new Set(['visitors']) })).toBe(true)
    expect(filtersOn({ show: 'all', hidden: new Set(['visitors']) })).toBe(true)
  })

  it('hangs an item whose link ends on no port the appliance can tell off its parent with no port', () => {
    // The hall switch hasn't answered over SNMP yet, so its uplink isn't known; the attic access point
    // is on it, on a port the router can't tell either.
    const unknown = [link(['appliance', 3], ['1', null]), link(['1', null], ['2', null])]
    const all = index(tree(infrastructure, unknown, [], EVERY_DEVICE)!)
    expect(all.get('item:1')?.up?.attach).toMatchObject({ port: 3, uplink: undefined })
    expect(all.get('item:2')?.up?.attach).toMatchObject({ port: undefined, uplink: undefined })
    expect(pathTo(all, 'item:2').map((n) => n.name)).toEqual(['Router', 'Hall switch', 'Attic AP'])
  })

  it('marks what an open anomaly is on, to draw it orange: an item, or a port and the cable leaving it', () => {
    const anomaly = (id: string, on: [string, number | null], accepted = false): Anomaly => ({
      id,
      spec: { accepted },
      status: { kind: on[1] === null ? 'no_group_vlan' : 'shared_port', on: { item: on[0], port: on[1] }, why: 'Why.', fix: null },
    })
    const anomalies = [anomaly('no_group_vlan:2', ['2', null]), anomaly('shared_port:1:5', ['1', 5]), anomaly('no_group_vlan:1', ['1', null], true)]
    const all = index(tree(infrastructure, links, devices, EVERY_DEVICE, anomalies)!)
    expect(all.get('item:2')?.node.attention).toBe(true)
    expect(all.get('item:1')?.node.attention, 'accepted, so closed').toBe(false)
    expect(all.get('item:1')?.node.ports.filter((p) => p.attention).map((p) => p.port)).toEqual([5])
    expect(all.get('item:2')?.up?.attach.attention, 'the cable from the hall switch2019s port 5').toBe(true)
    expect(all.get('device:4')?.up?.attach.attention).toBeFalsy()
  })

  it('marks a slow cable, to show its speed on the wire: a device’s alone on a port, or a link’s', () => {
    const slow = (on: [string, number], accepted = false): Anomaly => ({
      id: `slow_cable:${on[0]}:${on[1]}`,
      spec: { accepted },
      status: { kind: 'slow_cable', on: { item: on[0], port: on[1] }, why: 'Why.', fix: 'Fix.' },
    })
    const all = index(tree(infrastructure, links, devices, EVERY_DEVICE, [slow(['appliance', 2]), slow(['appliance', 4]), slow(['1', 2], true)])!)
    expect(all.get('device:1')?.up?.attach).toMatchObject({ slow: true, attention: true, speed: 1000 })
    expect(all.get('item:inferred-appliance-4')?.up?.attach).toMatchObject({ slow: true, attention: true, speed: 100 })
    expect(all.get('device:4')?.up?.attach, 'accepted, so closed').toMatchObject({ slow: false, attention: false })
    expect(all.get('item:1')?.up?.attach.slow).toBe(false)
  })


  it('marks the cable to a device alone on a port with an open anomaly', () => {
    const settings: Anomaly = {
      id: 'vlan_settings:1:2',
      spec: { accepted: false },
      status: { kind: 'vlan_settings', on: { item: '1', port: 2 }, why: 'Why.', fix: null },
    }
    const all = index(tree(infrastructure, links, devices, EVERY_DEVICE, [settings])!)
    expect(all.get('item:1')?.node.ports.filter((p) => p.attention).map((p) => p.port)).toEqual([2])
    expect(all.get('device:4')?.up?.attach.attention, 'the printer’s cable, from the hall switch’s port 2').toBe(true)
    expect(all.get('device:1')?.up?.attach.attention).toBe(false)
  })

  it('marks what hands out addresses on the LAN before Activate: an item, or the cable to a device', () => {
    const server = <T extends Infrastructure | Device>(t: T): T => ({ ...t, status: { ...t.status, dhcp_server: true } })
    const all = index(tree(infrastructure.map((i) => (i.id === '2' ? server(i) : i)), links, devices.map((d) => (d.id === '1' ? server(d) : d)), EVERY_DEVICE)!)
    expect(all.get('item:2')?.node.attention).toBe(true)
    expect(all.get('item:1')?.node.attention).toBe(false)
    expect(all.get('device:1')?.up?.attach.attention, 'the desktop’s cable, from the router’s port 2').toBe(true)
    expect(all.get('device:4')?.up?.attach.attention).toBe(false)
  })

  it('says which device is still on an old IP (#321)', () => {
    const old = (d: Device): Device => ({ ...d, status: { ...d.status, old_ip: true } })
    const all = index(tree(infrastructure, links, devices.map((d) => (d.id === '3' ? old(d) : d)), EVERY_DEVICE)!)
    expect(all.get('device:3')?.node.oldIp).toBe(true)
    expect(all.get('device:1')?.node.oldIp).toBeUndefined()
  })


  it('draws a switch or an access point nobody trusted yet where its links put it, greyed, and what is behind it greyed too, but no device', () => {
    // The spare switch, untrusted, on the router's port 5; the cellar AP, an extender the owner trusted
    // before trust went outward, on its port 2, and a printer on its port 3; the hall switch trusted by
    // cable, with its colour and no tick (#203).
    const cellar = infra('9', 'access_point', 'Cellar AP')
    const found = [...infrastructure, { ...cellar, status: { ...cellar.status, over_wifi: true } }]
    const placed = [...links, link(['appliance', 5], ['4', 8]), link(['4', 2], ['9', 1])]
    const all = index(tree(found, placed, [...devices, device('6', 'scanner', 'home', true, ['4', 3])], EVERY_DEVICE)!)
    expect(all.get('item:4')?.up?.parent.name).toBe('Router')
    expect(all.get('item:4')?.up?.attach).toMatchObject({ port: 5, uplink: 8 })
    expect(all.get('item:9')?.up?.parent.name, 'behind it, not off the router').toBe('Spare switch')
    expect(all.get('item:4')?.node).toMatchObject({ apart: 'untrusted', dim: true })
    expect(all.get('item:9')?.node).toMatchObject({ dim: true, trusted: true })
    expect(all.get('device:6')?.up?.parent.name).toBe('Spare switch')
    expect(all.get('device:6')?.node.dim, 'a device keeps its own look').toBeUndefined()
    for (const id of ['1', '2', '3', 'appliance', 'inferred-appliance-4']) expect(all.get(`item:${id}`)?.node.dim, id).toBeUndefined()
    expect(all.get('item:1')?.node.trusted, 'trusted by cable, by nobody: no tick').toBeUndefined()
  })

  it('draws a switch or an access point no link reaches, in the Black hole or not, off the router with no port, with its group', () => {
    const found = [
      ...infrastructure,
      infra('5', 'access_point', 'Old AP', { trusted: false, black_hole: true }),
      infra('6', 'switch', 'Gone switch', { trusted: true, black_hole: true }, [1, 2]),
    ]
    const all = index(tree(found, links, devices, EVERY_DEVICE)!)
    for (const id of ['4', '5', '6']) {
      expect(all.get(`item:${id}`)?.up?.parent.name).toBe('Router')
      expect(all.get(`item:${id}`)?.up?.attach.port).toBeUndefined()
    }
    expect(all.get('item:4')?.node.apart).toBe('untrusted')
    expect(all.get('item:5')?.node).toMatchObject({ apart: 'black_hole', dim: true })
    expect(all.get('item:6')?.node).toMatchObject({ apart: 'black_hole', dim: true })
    expect(all.get('item:1')?.node.apart).toBeUndefined()
    expect(all.get('item:appliance')?.node.apart).toBeUndefined()
  })

  it('draws one in the Black hole where its link puts it, greyed, and everything it cuts off greyed too, devices with their own groups', () => {
    // The hall switch in the Black hole, on the router's port 3 still: the attic access point and the
    // phone on its Wi-Fi behind it, the printer on its port 2.
    const found = infrastructure.map((i) => (i.id === '1' ? { ...i, spec: { ...i.spec, black_hole: true } } : i))
    const all = index(tree(found, links, devices, EVERY_DEVICE)!)
    expect(all.get('item:1')?.up?.attach).toMatchObject({ port: 3, uplink: 8 })
    expect(all.get('item:1')?.node).toMatchObject({ apart: 'black_hole', dim: true })
    expect(all.get('item:2')?.up?.parent.name, 'where it was').toBe('Hall switch')
    expect(all.get('item:2')?.node.dim).toBe(true)
    expect(all.get('device:3')?.node).toMatchObject({ dim: true, group: 'visitors' })
    expect(all.get('device:4')?.node).toMatchObject({ dim: true, group: 'untrusted' })
    for (const key of ['item:appliance', 'item:inferred-appliance-4', 'device:1', 'device:2']) expect(all.get(key)?.node.dim, key).toBeUndefined()
    // Hiding the Black hole hides what it cuts off.
    const hidden = index(tree(found, links, devices, { show: 'all', hidden: new Set(['black_hole']) })!)
    for (const key of ['item:1', 'item:2', 'device:3', 'device:4']) expect(hidden.get(key), key).toBeUndefined()
    expect(hidden.get('device:1')).toBeDefined()
  })

  it('hides a switch or an access point with its group: the Black hole’s, or Untrusted’s nobody trusted, but never a trusted one', () => {
    const found = [
      ...infrastructure.map((i) => (i.spec.kind === 'switch' || i.spec.kind === 'access_point' ? { ...i, spec: { ...i.spec, black_hole: false } } : i)),
      infra('5', 'access_point', 'Old AP', { trusted: false, black_hole: true }),
    ]
    const noHole = index(tree(found, links, devices, { show: 'all', hidden: new Set(['black_hole']) })!)
    expect(noHole.get('item:5')).toBeUndefined()
    expect(noHole.get('item:4')).toBeDefined()
    const noUntrusted = index(tree(found, links, devices, { show: 'all', hidden: new Set(['untrusted']) })!)
    expect(noUntrusted.get('item:4')).toBeUndefined()
    expect(noUntrusted.get('item:5')).toBeDefined()
    for (const id of ['1', '2', '3']) expect(noUntrusted.get(`item:${id}`), 'trusted').toBeDefined()
    expect(noUntrusted.get('device:4'), 'the printer, in Untrusted').toBeUndefined()
  })

  it('leaves out a device in Untrusted while it is offline, and a switch or an access point nobody trusted, even with every device drawn', () => {
    const found = [...infrastructure, infra('7', 'switch', 'Unplugged switch', { trusted: false, black_hole: false }), infra('8', 'switch', 'Old switch', { trusted: false, black_hole: true })]
    const offline = (i: Infrastructure) => (['7', '8', '3'].includes(i.id) ? { ...i, status: { ...i.status, online: false, shown: i.id !== '7' } } : i)
    const heard = [...devices, device('6', 'stranger', 'untrusted', false, ['1', 4], false), device('7', 'old phone', 'black_hole', false)]
    const all = index(tree(found.map(offline), links, heard, EVERY_DEVICE)!)
    expect(all.get('device:6')).toBeUndefined()
    expect(all.get('item:7')).toBeUndefined()
    expect(all.get('device:7'), 'in the Black hole').toBeDefined()
    expect(all.get('item:8'), 'in the Black hole').toBeDefined()
    expect(all.get('item:3'), 'trusted').toBeDefined()
    // Online again, each shows as it was.
    const back = index(tree(found, links, heard.map((d) => (d.id === '6' ? { ...d, status: { ...d.status, online: true, shown: true } } : d)), EVERY_DEVICE)!)
    expect(back.get('device:6')?.up?.parent.name).toBe('Hall switch')
    expect(back.get('item:7')?.node.apart).toBe('untrusted')
  })

  it('hangs an extender off the access point whose Wi-Fi it joined, on Wi-Fi with its signal and no port at either end, with its own clients on its Wi-Fi', () => {
    // The landing extender on the attic's Wi-Fi at -67 dBm; the e-reader on the extender's Wi-Fi.
    const found = [...infrastructure, infra('9', 'access_point', 'Landing extender')]
    const overWifi: Link = { id: '2:wifi:9', status: { ends: [{ item: '2', port: null }, { item: '9', port: null }], source: 'wifi_client', signal_dbm: -67 } }
    const onLanding = device('8', 'e-reader', 'home', true, ['9', null])
    const reader = { ...onLanding, status: { ...onLanding.status, signal_dbm: -58 } }
    const root = tree(found, [...links, overWifi], [...devices, reader], EVERY_DEVICE)!
    const all = index(root)
    expect(shape(root)['Attic AP']).toEqual(['Landing extender~', 'phone~'])
    const { port, uplink, speed, wifi, signal } = all.get('item:9')!.up!.attach
    expect({ port, uplink, speed, wifi, signal }).toEqual({ port: undefined, uplink: undefined, speed: undefined, wifi: true, signal: -67 })
    expect(all.get('device:8')?.up).toMatchObject({ parent: { name: 'Landing extender' }, attach: { wifi: true, signal: -58 } })
    expect(pathTo(all, 'device:8').map((n) => n.name)).toEqual(['Router', 'Hall switch', 'Attic AP', 'Landing extender', 'e-reader'])
  })

  it('draws an item alone, as its sheet’s disc does, as the map has it before anything hangs off it', () => {
    const anomalies: Anomaly[] = [
      { id: 'no_group_vlan:1', spec: { accepted: false }, status: { kind: 'no_group_vlan', on: { item: '1', port: null }, why: 'Why.', fix: null } },
      { id: 'shared_port:1:5', spec: { accepted: false }, status: { kind: 'shared_port', on: { item: '1', port: 5 }, why: 'Why.', fix: null } },
      { id: 'shared_port:2:1', spec: { accepted: false }, status: { kind: 'shared_port', on: { item: '2', port: 1 }, why: 'Why.', fix: null } },
    ]
    const all = index(tree(infrastructure, links, devices, EVERY_DEVICE, anomalies)!)
    // Greyed or not is where it hangs (behind one nobody trusted yet), so the map's own.
    for (const item of infrastructure) expect(itemNode(item, anomalies)).toEqual({ ...all.get(`item:${item.id}`)?.node, children: [], dim: undefined })
    expect(itemNode(infrastructure[0], anomalies)).toMatchObject({ kind: 'switch', attention: true, apart: undefined })
    expect(itemNode(infrastructure[3]).apart).toBe('untrusted')
  })

  it('has no tree until the appliance lists itself', () => {
    expect(tree(infrastructure.filter((i) => i.id !== 'appliance'), links, devices, EVERY_DEVICE)).toBeUndefined()
  })
})

describe('a device on the network in several places at once (#256)', () => {
  // The desktop's cable alone on the router's port 2, its Wi-Fi on the attic access point.
  const desktop = device('1', 'desktop', 'home', true, ['appliance', 2])
  const both: Device = {
    ...desktop,
    status: {
      ...desktop.status,
      attachment_points: [
        { at: { item: 'appliance', port: 2 }, separation: 'strong', unknown: false, link_speed_mbps: 1000 },
        { at: { item: '2', port: null }, separation: 'weak', unknown: false, signal_dbm: -60 },
      ],
    },
  }

  it('hangs it once, off the place of its newest address, with a line from each other place', () => {
    const root = tree(infrastructure, links, [both], EVERY_DEVICE)!
    const all = index(root)
    const node = all.get('device:1')!
    expect(node.up?.parent.id).toBe('appliance')
    expect([...all.values()].filter(({ node: n }) => n.id === '1' && n.kind === 'device')).toHaveLength(1)
    expect(node.node.elsewhere?.map(({ parent, attach }) => [parent.id, attach.port, attach.wifi, attach.signal])).toEqual([['2', undefined, true, -60]])
    expect(all.get('item:2')!.node.alsoHere).toBe(1)
  })

  it('draws no line from a place whose item isn’t on the map', () => {
    const away: Device = { ...both, status: { ...both.status, attachment_points: [both.status.attachment_points[0], { at: { item: 'gone', port: 3 }, separation: 'weak', unknown: false }] } }
    expect(index(tree(infrastructure, links, [away], EVERY_DEVICE)!).get('device:1')!.node.elsewhere).toBeUndefined()
  })

  it('greys only the line from a place in the Black hole', () => {
    const holed = infrastructure.map((i) => (i.id === '2' ? { ...i, spec: { ...i.spec, black_hole: true } } : i))
    const node = index(tree(holed, links, [both], EVERY_DEVICE)!).get('device:1')!.node
    expect(node.dim).toBeUndefined()
    expect(node.elsewhere?.[0].cut).toBe(true)
  })
})

describe('a phone on the router’s USB', () => {
  const phone = (sharing: boolean, inUse = false): Wan['status']['mobile'][number] => ({ id: 'EXAMPLE0001', name: 'Example phone', sharing, in_use: inUse, internet: inUse, lease: null })
  const drawn = (mobile: boolean, cable: boolean, ...phones: Wan['status']['mobile']) => on({ port: mobile ? null : 1, mobile: true }, cable, phones)
  const on = (spec: Pick<Wan['spec'], 'port' | 'mobile'>, cable: boolean, phones: Wan['status']['mobile']) => {
    const wan: Wan = {
      id: '1',
      spec: { ...spec, end_mobile_after: 'one_minute' },
      status: { checking: false, lease: cable ? { address: '198.51.100.102', gateway: null } : null, internet: cable, ports: [1, 2, 3, 4, 5], other_routers: [], held_addresses: [], vlan_servers: [], mobile: phones },
    }
    const root = tree(infrastructure, links, [], ONLINE_ONLY, [], wan)!
    return { internet: root.internet, down: root.internetDown, phones: root.children.filter((a) => a.item.kind === 'phone') }
  }

  it('is no internet connection until it shares its internet', () => {
    const { internet, phones } = drawn(false, true, phone(false))
    expect(internet).toEqual({ connection: { inUse: true, broken: false } })
    expect(phones).toMatchObject([{ usb: 101, item: { name: 'Example phone', state: 'Not sharing' } }])
    expect(phones[0].item.connection).toBeUndefined()
  })

  it('stands in for the cable as the second', () => {
    const { internet, down, phones } = drawn(false, false, phone(true, true))
    expect([internet, down]).toEqual([{ connection: { inUse: false, broken: true, number: 1 } }, true])
    expect(phones[0].item).toMatchObject({ state: 'In use', connection: { inUse: true, broken: false, number: 2 } })
  })

  it('is the Internet itself in a home with no internet cable', () => {
    const { internet, down, phones } = drawn(true, false, phone(true, true))
    expect([internet, down, phones]).toEqual([{ connection: { inUse: true, broken: false }, via: 'Example phone', usb: 101 }, undefined, []])
  })

  it('is on the map with no Internet beside it while neither a port nor mobile internet is on', () => {
    for (const mobile of [false, null]) {
      const { internet, down, phones } = on({ port: null, mobile }, false, [phone(true)])
      expect([internet, down, phones.length]).toEqual([null, undefined, 1])
    }
  })
})
