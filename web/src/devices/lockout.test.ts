import { describe, expect, it } from 'vitest'
import type { Device, Group } from '../api/client'
import { forgetRuledOut, groupPauseRuledOut, moveRuledOut, pauseRuledOut } from './lockout'

const device = (over: { group?: string; paused?: boolean; mine?: boolean; name?: string } = {}): Device => ({
  id: '1',
  spec: { name: over.name ?? 'tablet', group: over.group ?? 'home', paused: over.paused ?? false },
  status: { first_seen: '', last_seen: '', hardware_addresses: [], online: true, this_device: over.mine ?? true },
})

const group = (id: string, over: { management?: boolean; paused?: boolean; name?: string } = {}): Group => ({
  id,
  spec: { name: over.name ?? id, management: over.management ?? true, paused: over.paused ?? false },
  status: { access: 'free', built_in: true, fixed: false },
})

describe('moving a device', () => {
  it('is never ruled out for another device than this one', () => {
    expect(moveRuledOut(device({ mine: false }), group('black_hole', { management: false }))).toBeUndefined()
  })

  it('is never ruled out to the group it is in already', () => {
    expect(moveRuledOut(device({ group: 'untrusted' }), group('untrusted', { management: false }))).toBeUndefined()
  })

  it('is allowed to a group with management access that is not paused', () => {
    expect(moveRuledOut(device(), group('visitors'))).toBeUndefined()
  })

  it('is ruled out to a group without management access, a paused group, or while the device is paused', () => {
    const why = '"tablet" is the device you are using: moving it to access group "Black hole" could cut you off, so you can\'t move it.'
    expect(moveRuledOut(device(), group('black_hole', { management: false, name: 'Black hole' }))).toBe(why)
    expect(moveRuledOut(device(), group('visitors', { paused: true }))).toMatch(/could cut you off/)
    expect(moveRuledOut(device({ paused: true }), group('visitors'))).toMatch(/could cut you off/)
  })
})

describe('pausing a device', () => {
  it('is ruled out only for this device, and only to pause it', () => {
    expect(pauseRuledOut(device())).toBe('"tablet" is the device you are using: pausing it would cut you off, so you can\'t pause it.')
    expect(pauseRuledOut(device({ paused: true }))).toBeUndefined()
    expect(pauseRuledOut(device({ mine: false }))).toBeUndefined()
  })
})

describe('pausing a group', () => {
  it('is ruled out for the group this device is in, unless it is paused already', () => {
    const devices = [device({ mine: false, group: 'visitors' }), device({ group: 'home' })]
    expect(groupPauseRuledOut(group('home', { name: 'Home' }), devices)).toBe(
      'The device you are using, "tablet", is in access group "Home": pausing the group would cut you off, so you can\'t pause it.',
    )
    expect(groupPauseRuledOut(group('home', { paused: true }), devices)).toBeUndefined()
    expect(groupPauseRuledOut(group('visitors'), devices)).toBeUndefined()
  })

  it('is never ruled out while the page knows no device, or none is this one', () => {
    expect(groupPauseRuledOut(group('home'), undefined)).toBeUndefined()
    expect(groupPauseRuledOut(group('home'), [device({ mine: false })])).toBeUndefined()
  })
})

describe('forgetting a device', () => {
  it('is ruled out only for this device, which would come back in Untrusted', () => {
    const untrusted = group('untrusted', { management: false })
    expect(forgetRuledOut(device(), untrusted)).toBe('"tablet" is the device you are using: forgetting it could cut you off, so you can\'t forget it.')
    expect(forgetRuledOut(device({ mine: false }), untrusted)).toBeUndefined()
    expect(forgetRuledOut(device(), group('untrusted'))).toBeUndefined()
  })
})
