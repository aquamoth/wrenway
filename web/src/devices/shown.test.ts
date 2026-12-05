import { describe, expect, it } from 'vitest'
import type { Device, Infrastructure } from '../api/client'
import { isShown } from './shown'

const device = (group: string, online: boolean): Device => ({
  id: '1',
  spec: { name: 'tablet', group, paused: false },
  status: { online, first_seen: '2030-01-07T21:00:00Z', last_seen: '2030-01-07T21:00:00Z', hardware_addresses: ['02:00:00:00:00:01'], this_device: false, attachment_point: null, link_speed_mbps: null, signal_dbm: null },
})
const item = (kind: Infrastructure['spec']['kind'], group: string | null, trusted: boolean | null, online: boolean): Infrastructure => ({
  id: '21',
  spec: { kind, name: 'hall-switch', group, trusted },
  status: { adoptable: false, online, model: null, ports: [] },
})

describe('what the web UI shows', () => {
  it('shows every device online, whatever its group', () => {
    for (const group of ['home', 'visitors', 'untrusted', 'black_hole']) expect(isShown(device(group, true))).toBe(true)
  })

  it('hides a device in Untrusted while it is offline, and shows an offline one in any other group', () => {
    expect(isShown(device('untrusted', false))).toBe(false)
    for (const group of ['home', 'visitors', 'black_hole']) expect(isShown(device(group, false))).toBe(true)
  })

  it('hides a switch or an access point nobody trusted while it is offline, but none in the Black hole', () => {
    expect(isShown(item('switch', 'untrusted', false, false))).toBe(false)
    expect(isShown(item('access_point', 'untrusted', false, false))).toBe(false)
    expect(isShown(item('switch', 'untrusted', false, true))).toBe(true)
    expect(isShown(item('switch', 'untrusted', true, false)), 'trusted').toBe(true)
    expect(isShown(item('switch', 'black_hole', false, false))).toBe(true)
  })

  it('always shows the router and an inferred switch', () => {
    expect(isShown(item('appliance', null, null, false))).toBe(true)
    expect(isShown(item('inferred_switch', null, null, false))).toBe(true)
  })
})
