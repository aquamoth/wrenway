import { describe, expect, it } from 'vitest'
import type { Infrastructure, Schemas } from '../api/client'
import { adoptedCheckFailed, isBeforeSetUp, rowLine, setupLine, stageOf } from './stage'

type Adoption = Schemas['Adoption']
const adoption = (state: Adoption['state'], more: Partial<Adoption> = {}): Adoption => ({ state, retry: false, recovery_password_available: false, asks_label_password: false, ...more })

const item = (adoption: Adoption | null, status: Partial<Infrastructure['status']> = {}, spec: Partial<Infrastructure['spec']> = {}): Infrastructure => ({
  id: '2',
  spec: { poe_off: [], kind: 'switch', name: 'Hall switch', black_hole: false, trusted: true, ...spec },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online: true, ports: [], check: 'unchecked', adoption, ...status },
})

describe('stageOf', () => {
  it('follows the router’s adoption state, two of which only wait', () => {
    for (const state of ['offered', 'adopting', 'failed', 'adopted', 'unadopted'] as const) expect(stageOf(item(adoption(state)))).toBe(state)
    expect(stageOf(item(adoption('placing')))).toBe('waiting')
    expect(stageOf(item(adoption('after_another')))).toBe('waiting')
  })

  it('is still a failure while the router can try again from it', () => {
    expect(stageOf(item(adoption('offered', { retry: true, why: 'It stopped answering.' })))).toBe('failed')
  })

  it('is the owner’s to set up by hand where the router can’t adopt it, or not without a factory reset', () => {
    expect(stageOf(item(null))).toBe('by_hand')
    expect(stageOf(item(adoption('needs_factory_reset')))).toBe('by_hand')
  })

  it('has the Black hole win over trust, and trust over adoption', () => {
    expect(stageOf(item(adoption('adopted'), {}, { trusted: false }))).toBe('untrusted')
    expect(stageOf(item(adoption('adopted'), {}, { trusted: false, black_hole: true }))).toBe('black_hole')
  })

  it('knows when the router is still to set it up', () => {
    expect((['offered', 'waiting', 'adopting', 'failed'] as const).every(isBeforeSetUp)).toBe(true)
    expect((['black_hole', 'untrusted', 'adopted', 'unadopted', 'by_hand'] as const).some(isBeforeSetUp)).toBe(false)
  })
})

describe('rowLine', () => {
  const text = (i: Infrastructure) => rowLine(i).text

  it('says whether it is there, unless it waits for something or something went wrong', () => {
    expect(rowLine(item(adoption('adopted')))).toEqual({ tone: 'good', text: 'Online' })
    expect(rowLine(item(null))).toEqual({ tone: 'good', text: 'Online' })
    expect(text(item(adoption('offered')))).toBe('Not set up')
    expect(text(item(adoption('adopting')))).toBe('Adopting…')
    expect(rowLine(item(adoption('failed')))).toEqual({ tone: 'bad', text: 'Adoption failed' })
    expect(text(item(adoption('failed'), { online: false }))).toBe('Offline')
    expect(text(item(null, { online: false }, { trusted: false }))).toBe('Not trusted yet')
    expect(text(item(null, {}, { trusted: false, black_hole: true }))).toBe('Black hole')
  })

  it('says of the router only whether it is there', () => {
    expect(text(item(null, {}, { kind: 'appliance', trusted: null, black_hole: null }))).toBe('Online')
  })
})

describe('setupLine', () => {
  const text = (i: Infrastructure) => setupLine(i).text

  it('says how it is set up in every stage', () => {
    expect(text(item(null, {}, { black_hole: true }))).toBe('Black hole')
    expect(text(item(null, {}, { trusted: false }))).toBe('Not trusted')
    expect(text(item(adoption('offered')))).toBe('Not set up')
    expect(text(item(adoption('after_another')))).toBe('Not set up')
    expect(text(item(adoption('adopting')))).toBe('Adopting…')
    expect(text(item(adoption('failed')))).toBe('Adoption failed')
    expect(text(item(adoption('adopted')))).toBe('Adopted ✓')
    expect(text(item(adoption('unadopted'), { check: 'passed' }))).toBe('Un-adopted')
  })

  it('says how the check of one set up by hand went', () => {
    expect(text(item(null))).toBe('Not checked')
    expect(text(item(null, { check: 'passed' }))).toBe('By hand ✓')
    expect(setupLine(item(null, { check: 'failed', check_failure: { reason: 'ports', why: 'Why.', ports: [8] } }))).toEqual({ tone: 'bad', text: 'Check failed · port 8' })
  })

  it('tells in the same row that the router sets an adopted one’s ports, or couldn’t', () => {
    expect(setupLine(item(adoption('adopted', { ports: { updating: true, ports: [3] } })))).toEqual({ tone: 'busy', text: 'Updating its ports…' })
    expect(setupLine(item(adoption('adopted', { ports: { updating: false, ports: [3], failure: 'It took too long.' } })))).toEqual({ tone: 'bad', text: 'Ports not updated' })
  })

  it('tells of an adopted one’s failed check only where the router doesn’t keep its ports itself', () => {
    const failed: Partial<Infrastructure['status']> = { check: 'failed', check_failure: { reason: 'no_answer', why: 'Why.', ports: [] } }
    expect(text(item(adoption('adopted'), failed))).toBe('Check failed · no answer')
    const follows = item(adoption('adopted', { ports: { updating: false, ports: [] } }), failed)
    expect([adoptedCheckFailed(follows), text(follows)]).toEqual([false, 'Adopted ✓'])
  })
})
