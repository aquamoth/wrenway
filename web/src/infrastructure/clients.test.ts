import { describe, expect, it } from 'vitest'
import type { Device, Infrastructure, Schemas } from '../api/client'
import { extenders, wifiClients, wifiSignal } from './clients'

const device = (id: string, name: string, online: boolean, at: [string, number | null] | null, signal: number | null = null): Device => ({
  id,
  spec: { name, group: 'home', paused: false },
  status: {
    dhcp_server: false,
    old_ip: false,
    shown: true,
    online,
    first_seen: '2030-01-07T21:00:00Z',
    last_seen: '2030-01-07T21:00:00Z',
    hardware_addresses: [`02:00:00:00:00:0${id}`],
    this_device: false,
    attachment_point: at ? { item: at[0], port: at[1] } : null,
    attachment_points: at ? [{ at: { item: at[0], port: at[1] }, separation: 'weak', unknown: false, signal_dbm: signal }] : [],
    signal_dbm: signal,
  },
})

describe('an access point’s Wi-Fi clients', () => {
  it('are the devices online on its Wi-Fi, by name', () => {
    const devices = [
      device('1', 'tablet', true, ['ap', null], -48),
      device('2', 'E-reader', true, ['ap', null], -71),
      device('3', 'desktop', true, ['office', 2]),
      device('4', 'laptop', true, ['other-ap', null], -60),
      device('5', 'phone', true, ['ap', null]),
    ]
    expect(wifiClients('ap', devices).map((d) => d.spec.name)).toEqual(['E-reader', 'phone', 'tablet'])
  })

  it('leave out one gone offline: it may be gone for good, or turn up on another access point', () => {
    expect(wifiClients('ap', [device('1', 'tablet', false, ['ap', null])])).toEqual([])
  })

  it('leave out one on a port of its, which is a cable', () => {
    expect(wifiClients('ap', [device('1', 'desktop', true, ['ap', 1])])).toEqual([])
  })

  it('leave out one the appliance only puts there since it can’t tell where it is', () => {
    const lost = device('1', 'laptop', true, ['ap', null])
    lost.status.attachment_points[0].unknown = true
    expect(wifiClients('ap', [lost])).toEqual([])
  })

  it('include one on its cable elsewhere too, with the signal it has here (#256)', () => {
    const laptop = device('1', 'laptop', true, ['office', 2])
    laptop.status.attachment_points.push({ at: { item: 'ap', port: null }, separation: 'weak', unknown: false, signal_dbm: -58 })
    expect(wifiClients('ap', [laptop])).toEqual([laptop])
    expect(wifiSignal(laptop, 'ap')).toBe(-58)
    expect(wifiSignal(laptop, 'office')).toBeUndefined()
  })
})

describe('the extenders on an access point’s Wi-Fi', () => {
  const ap = (id: string, name: string, online = true): Infrastructure => ({
    id,
    spec: { poe_off: [], kind: 'access_point', name, black_hole: false, trusted: true },
    status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online, ports: [] },
  })
  const overWifi = (near: string, far: string, signal: number): Schemas['Link'] => ({
    id: `${near}:wifi:${far}`,
    status: { ends: [{ item: near, port: null }, { item: far, port: null }], source: 'wifi_client', signal_dbm: signal },
  })
  const cabled: Schemas['Link'] = { id: 'ap:1', status: { ends: [{ item: 'ap', port: 1 }, { item: 'cabled', port: 1 }], source: 'lldp' } }

  it('are the access points online that joined its Wi-Fi, by name, each with its signal', () => {
    const infrastructure = [ap('ap', 'Living room AP'), ap('9', 'Landing extender'), ap('8', 'Garage extender'), ap('7', 'Shed extender', false), ap('cabled', 'Cabled AP'), ap('6', 'Far extender')]
    const links = [overWifi('ap', '9', -67), overWifi('ap', '8', -74), overWifi('ap', '7', -80), cabled, overWifi('9', '6', -70)]
    expect(extenders('ap', infrastructure, links)).toEqual([
      { item: infrastructure[2], signal: -74 },
      { item: infrastructure[1], signal: -67 },
    ])
  })
})
