import { describe, expect, it } from 'vitest'
import type { Anomaly, Device, Infrastructure, Schemas } from '../api/client'
import { anomaliesOf, anomaliesOfDevice } from './ItemAnomalies'

// The hall switch on the router's port 3, the desk switch on its port 2, and the desktop alone on
// the router's port 2. The router's port 2 and the hall switch's port 2 have slow cables.

const anomaly = (item: string, port: number, accepted = false): Anomaly => ({
  id: `slow_cable:${item}:${port}`,
  spec: { accepted },
  status: { kind: 'slow_cable', on: { item, port }, why: 'Why.', fix: 'Fix.' },
})
const infra = (id: string): Infrastructure => ({
  id,
  spec: { poe_off: [], kind: 'switch', name: id, trusted: true, black_hole: false },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online: true, ports: [] },
})
const link = (near: [string, number], far: [string, number]): Schemas['Link'] => ({
  id: `${near[0]}:${near[1]}`,
  status: { ends: [{ item: near[0], port: near[1] }, { item: far[0], port: far[1] }], source: 'lldp' },
})
const desktop = (port: number | null): Device => ({
  id: '1',
  spec: { name: 'desktop', group: 'home', paused: false },
  status: { shown: true, dhcp_server: false, old_ip: false, online: true, first_seen: '2030-01-07T21:00:00Z', last_seen: '2030-01-07T21:00:00Z', hardware_addresses: [], this_device: false, attachment_point: { item: 'appliance', port }, attachment_points: [{ at: { item: 'appliance', port }, separation: 'strong', unknown: false }] },
})
const anomalies = [anomaly('appliance', 2), anomaly('1', 2), anomaly('1', 5, true)]
const links = [link(['appliance', 3], ['1', 8]), link(['1', 2], ['2', 1])]

describe('which anomalies a sheet shows', () => {
  it('shows an item those on it and on the port its own cable leaves from, but no accepted one', () => {
    expect(anomaliesOf(infra('1'), anomalies, links).map((a) => a.id)).toEqual(['slow_cable:1:2'])
    expect(anomaliesOf(infra('2'), anomalies, links).map((a) => a.id)).toEqual(['slow_cable:1:2'])
  })

  it('shows a device the one on the port it is alone on', () => {
    expect(anomaliesOfDevice(desktop(2), anomalies).map((a) => a.id)).toEqual(['slow_cable:appliance:2'])
    expect(anomaliesOfDevice(desktop(null), anomalies)).toEqual([])
  })
})
