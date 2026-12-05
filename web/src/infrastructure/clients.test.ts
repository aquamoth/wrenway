import { describe, expect, it } from 'vitest'
import type { Device } from '../api/client'
import { wifiClients } from './clients'

const device = (id: string, name: string, online: boolean, at: [string, number | null] | null, signal: number | null = null): Device => ({
  id,
  spec: { name, group: 'home', paused: false },
  status: {
    online,
    first_seen: '2030-01-07T21:00:00Z',
    last_seen: '2030-01-07T21:00:00Z',
    hardware_addresses: [`02:00:00:00:00:0${id}`],
    this_device: false,
    attachment_point: at ? { item: at[0], port: at[1] } : null,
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
})
