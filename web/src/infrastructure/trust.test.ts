import { describe, expect, it } from 'vitest'
import type { Infrastructure, Schemas } from '../api/client'
import { checkFailed, settingsPage, waitsFor, offersTrust } from './trust'

const item = (id: string, kind: Infrastructure['spec']['kind'], trusted: boolean | null): Infrastructure => ({
  id,
  spec: { kind, name: `${id}-name`, black_hole: trusted === null ? null : false, trusted },
  status: { adoptable: false, over_wifi: false, online: true, ports: [] },
})
/** A link from `near` (nearer the router) to `far`. */
const link = (near: string, far: string): Schemas['Link'] => ({
  id: `${near}:1`,
  status: { ends: [{ item: near, port: 1 }, { item: far }], source: 'lldp' },
})

const router = item('appliance', 'appliance', null)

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

describe('what an item’s Trust waits for', () => {
  it('waits for nothing on the router, or behind trusted switches and an inferred switch', () => {
    const office = item('office', 'switch', true)
    const desk = item('desk', 'inferred_switch', null)
    const ap = item('ap', 'access_point', false)
    const all = [router, office, desk, ap]
    expect(waitsFor(office, all, [link('appliance', 'office')])).toBeUndefined()
    expect(waitsFor(ap, all, [link('appliance', 'office'), link('office', 'desk'), link('desk', 'ap')])).toBeUndefined()
  })

  it('waits for the untrusted switch nearest the router on its way up', () => {
    const office = item('office', 'switch', false)
    const hall = item('hall', 'switch', false)
    const ap = item('ap', 'access_point', false)
    const links = [link('appliance', 'office'), link('office', 'hall'), link('hall', 'ap')]
    expect(waitsFor(ap, [router, office, hall, ap], links)?.id).toBe('office')
    expect(waitsFor(hall, [router, office, hall, ap], links)?.id).toBe('office')
    expect(waitsFor(ap, [router, { ...office, spec: { ...office.spec, trusted: true } }, hall, ap], links)?.id).toBe('hall')
  })

  it('waits for nothing where no link reaches it, and never loops', () => {
    const ap = item('ap', 'access_point', false)
    const hall = item('hall', 'switch', false)
    expect(waitsFor(ap, [router, ap], [])).toBeUndefined()
    expect(waitsFor(ap, [router, hall, ap], [link('hall', 'ap'), link('ap', 'hall')])?.id).toBe('hall')
  })
})

describe('why a check failed, on Check settings itself', () => {
  const failed = (reason: Schemas['CheckReason'] | undefined, on: { ports?: number[]; vlan?: number } = {}): Infrastructure => ({
    ...item('hall', 'switch', true),
    status: { adoptable: false, over_wifi: false, online: true, ports: [], check: 'failed', check_failure: reason && { reason, why: 'Why it failed.', ports: on.ports ?? [], vlan: on.vlan } },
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
