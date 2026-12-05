import { describe, expect, it } from 'vitest'
import type { Anomaly, Device, Infrastructure } from '../../api/client'
import { EVERY_DEVICE, index, pathTo, scheme, type Link, type Node } from './scheme'

// A household, as the appliance lists it: the router with a desktop alone on port 2, the hall switch
// (reported) on port 3, an inferred switch on port 4 with a laptop behind it, the attic access point
// on port 5 of the hall switch with a phone on its Wi-Fi, a printer on port 2 of the hall switch, a
// shed switch the owner trusted that no link reaches, a switch the router found that nobody trusted yet, and a tablet not heard
// on any port since the box restarted.

const infra = (id: string, kind: Infrastructure['spec']['kind'], name: string, extra: Partial<Infrastructure['spec']> = {}, ports: number[] = []): Infrastructure => ({
  id,
  spec: { kind, name, trusted: kind === 'switch' || kind === 'access_point' ? true : null, group: null, ...extra },
  status: { adoptable: false, online: true, model: null, ports: ports.map((port) => ({ port, wan: id === 'appliance' && port === 1, wifi: false })) },
})
const link = (near: [string, number | null], far: [string, number | null], speed?: number): Link => ({
  id: `${near[0]}:${near[1]}`,
  status: { ends: [{ item: near[0], port: near[1] }, { item: far[0], port: far[1] }], source: 'lldp', speed_mbps: speed ?? null },
})
const device = (id: string, name: string, group: string, online: boolean, at?: [string, number | null]): Device => ({
  id,
  spec: { name, group, paused: false },
  status: {
    online,
    first_seen: '2030-01-07T21:00:00Z',
    last_seen: '2030-01-07T21:00:00Z',
    hardware_addresses: [`02:00:00:00:00:0${id}`],
    this_device: false,
    attachment_point: at ? { item: at[0], port: at[1] } : null,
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

describe('the scheme’s tree', () => {
  it('hangs each item off its link’s nearer end and each device off its attachment point, in port order', () => {
    const root = scheme(infrastructure, links, devices, EVERY_DEVICE)!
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

  it('draws only online or only offline devices, and hides an access group’s, but keeps every switch and access point', () => {
    const online = scheme(infrastructure, links, devices, { show: 'online', hidden: new Set() })!
    expect(shape(online)).toEqual({ Router: ['desktop@2', 'Hall switch@3', 'Inferred switch on port 4@4', 'Shed switch', 'Spare switch'], 'Hall switch': ['printer@2', 'Attic AP@5'], 'Attic AP': ['phone~'] })
    const offline = scheme(infrastructure, links, devices, { show: 'offline', hidden: new Set(['home']) })!
    expect(shape(offline)).toEqual({ Router: ['Hall switch@3', 'Inferred switch on port 4@4', 'Shed switch', 'Spare switch'], 'Hall switch': ['Attic AP@5'] })
  })

  it('hangs an item whose link ends on no port the appliance can tell off its parent with no port', () => {
    // The hall switch hasn't answered over SNMP yet, so its uplink isn't known; the attic access point
    // is on it, on a port the router can't tell either.
    const unknown = [link(['appliance', 3], ['1', null]), link(['1', null], ['2', null])]
    const all = index(scheme(infrastructure, unknown, [], EVERY_DEVICE)!)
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
    const all = index(scheme(infrastructure, links, devices, EVERY_DEVICE, anomalies)!)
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
    const all = index(scheme(infrastructure, links, devices, EVERY_DEVICE, [slow(['appliance', 2]), slow(['appliance', 4]), slow(['1', 2], true)])!)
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
    const all = index(scheme(infrastructure, links, devices, EVERY_DEVICE, [settings])!)
    expect(all.get('item:1')?.node.ports.filter((p) => p.attention).map((p) => p.port)).toEqual([2])
    expect(all.get('device:4')?.up?.attach.attention, 'the printer’s cable, from the hall switch’s port 2').toBe(true)
    expect(all.get('device:1')?.up?.attach.attention).toBe(false)
  })


  it('draws a switch or an access point the router found and nobody trusted yet off the router with no port, marked untrusted, but none in the Black hole', () => {
    const found = [...infrastructure, infra('5', 'access_point', 'Old AP', { trusted: false, group: 'black_hole' }), infra('6', 'switch', 'Gone switch', { trusted: true, group: 'black_hole' })]
    const all = index(scheme(found, links, devices, EVERY_DEVICE)!)
    expect(all.get('item:4')?.up?.parent.name).toBe('Router')
    expect(all.get('item:4')?.up?.attach.port).toBeUndefined()
    expect(all.get('item:4')?.node.untrusted).toBe(true)
    expect(all.get('item:1')?.node.untrusted).toBe(false)
    expect(all.get('item:appliance')?.node.untrusted).toBe(false)
    expect(all.get('item:5')).toBeUndefined()
    expect(all.get('item:6')).toBeUndefined()
  })

  it('has no tree until the appliance lists itself', () => {
    expect(scheme(infrastructure.filter((i) => i.id !== 'appliance'), links, devices, EVERY_DEVICE)).toBeUndefined()
  })
})
