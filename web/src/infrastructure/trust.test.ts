import { describe, expect, it } from 'vitest'
import type { Infrastructure, Schemas } from '../api/client'
import { checkFailed, settingsPage, offersTrust } from './trust'

const item = (id: string, kind: Infrastructure['spec']['kind'], trusted: boolean | null): Infrastructure => ({
  id,
  spec: { poe_off: [], kind, name: `${id}-name`, black_hole: trusted === null ? null : false, trusted },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, online: true, ports: [] },
})

describe('who has Trust and who opens its settings instead (#203)', () => {
  it('gives Trust to one reached over Wi-Fi, and to one the owner untrusted (#208); one reached by cable is trusted at once', () => {
    const hall = item('hall', 'switch', true)
    expect(offersTrust(hall)).toBe(false)
    expect(offersTrust({ ...hall, status: { ...hall.status, over_wifi: true } })).toBe(true)
    expect(offersTrust(item('hall', 'switch', false))).toBe(true)
  })

  it('opens the settings page at the item’s address now, and none while it has no address', () => {
    const hall = item('hall', 'switch', true)
    expect(settingsPage(hall)).toBeUndefined()
    expect(settingsPage({ ...hall, status: { ...hall.status, ip_address: '192.0.2.40' } })).toBe('http://192.0.2.40')
  })
})

describe('why a check failed, on Check settings itself', () => {
  const failed = (reason: Schemas['CheckReason'] | undefined, on: { ports?: number[]; vlan?: number } = {}): Infrastructure => ({
    ...item('hall', 'switch', true),
    status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, online: true, ports: [], check: 'failed', check_failure: reason && { reason, why: 'Why it failed.', ports: on.ports ?? [], vlan: on.vlan } },
  })

  it('names each reason in a word or two', () => {
    expect(['no_answer', 'something_else', 'public', 'writes', 'pin', 'password'].map((r) => checkFailed(failed(r as Schemas['CheckReason'])))).toEqual([
      'no answer',
      'another device',
      'public on',
      'can write',
      'identity changed',
      'password refused',
    ])
  })

  it('names the ports that differ from the steps, and the VLAN the management is to be on (#199)', () => {
    expect(checkFailed(failed('ports', { ports: [10] }))).toBe('port 10')
    expect(checkFailed(failed('ports', { ports: [3, 10] }))).toBe('ports 3, 10')
    expect(checkFailed(failed('ports', { ports: [3, 5, 10] }))).toBe('3 ports')
    expect(checkFailed(failed('management_vlan', { vlan: 99 }))).toBe('VLAN 99')
  })

  it('says no answer when the router gave no reason', () => {
    expect(checkFailed(failed(undefined))).toBe('no answer')
  })
})
