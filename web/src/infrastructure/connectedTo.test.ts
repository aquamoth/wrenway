import { describe, expect, it } from 'vitest'
import type { Infrastructure, Schemas } from '../api/client'
import { onePort, connectedTo } from './connectedTo'

const item = (id: string, ports: { port: number; wifi?: boolean }[]): Infrastructure => ({
  id,
  spec: { poe_off: [], kind: 'access_point', name: id, black_hole: false, trusted: true },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online: true, ports: ports.map(({ port, wifi }) => ({ port, wan: false, wifi: !!wifi })) },
})
/** A link from `near` (nearer the router) to `far`. */
const link = (near: [string, number | null], far: [string, number | null], speed?: number): Schemas['Link'] => ({
  id: `${near[0]}:${near[1]}`,
  status: { ends: [{ item: near[0], port: near[1] }, { item: far[0], port: far[1] }], source: 'lldp', speed_mbps: speed ?? null },
})

describe('an item with one port', () => {
  it('has one cable port at most: an access point’s radio is no port', () => {
    expect(onePort(item('ap', [{ port: 1 }, { port: 2, wifi: true }]))).toBe(true)
    expect(onePort(item('ap', [{ port: 1 }]))).toBe(true)
    expect(onePort(item('ap', []))).toBe(true)
    expect(onePort(item('switch', [{ port: 1 }, { port: 2 }]))).toBe(false)
  })
})

describe('what an item’s way up is connected to', () => {
  it('is the link it is the far end of: the item and port nearer the router, and its speed', () => {
    const links = [link(['appliance', 4], ['office', 8], 1000), link(['office', 1], ['ap', 1], 100), link(['ap', 1], ['beyond', null])]
    expect(connectedTo('ap', links)).toEqual({ item: 'office', port: 1, speed: 100 })
    expect(connectedTo('office', links)).toEqual({ item: 'appliance', port: 4, speed: 1000 })
  })

  it('is over Wi-Fi for an extender, with the signal its access point hears it at', () => {
    const overWifi: Schemas['Link'] = { id: 'ap:wifi:ext', status: { ends: [{ item: 'ap', port: null }, { item: 'ext', port: null }], source: 'wifi_client', signal_dbm: -67 } }
    expect(connectedTo('ext', [overWifi])).toEqual({ item: 'ap', wifi: true, signal: -67 })
    expect(connectedTo('ap', [link(['office', 1], ['ap', 1], 100)])).not.toHaveProperty('wifi')
  })

  it('names no port or speed where the router can’t tell them', () => {
    expect(connectedTo('ap', [link(['desk', null], ['ap', null])])).toEqual({ item: 'desk' })
  })

  it('is none where no link reaches it', () => {
    expect(connectedTo('ap', [link(['ap', 1], ['beyond', null])])).toBeUndefined()
    expect(connectedTo('ap', [])).toBeUndefined()
  })
})
