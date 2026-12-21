import { describe, expect, it } from 'vitest'
import type { Infrastructure } from '../api/client'
import { poeState, poeText } from './poe'

describe('poeText', () => {
  it('says what a port powers, with its class where the switch tells it', () => {
    expect(poeText({ on: true, power: 'delivering', class: 4 })).toBe('Powering, class 4')
    expect(poeText({ on: true, power: 'delivering', class: null })).toBe('Powering')
  })

  it('says on, off or fault otherwise', () => {
    expect(poeText({ on: true, power: 'searching', class: null })).toBe('On')
    expect(poeText({ on: false, power: 'off', class: null })).toBe('Off')
    expect(poeText({ on: true, power: 'fault', class: null })).toBe('Fault')
  })

  it('says it is turning on or off until the switch has followed', () => {
    const on = { on: true, power: 'searching', class: null } as const
    expect(poeText(on, { on: false, changing: true })).toBe('Turning off…')
    expect(poeText({ on: false, power: 'off', class: null }, { on: true, changing: true })).toBe('Turning on…')
    expect(poeText(on, { on: true, changing: false })).toBe('On')
  })
})

describe('poeState', () => {
  const sw = (sets_poe: boolean, poe_off: number[]) =>
    ({ spec: { poe_off }, status: { adoption: sets_poe ? { sets_poe } : null } }) as unknown as Infrastructure
  const on = { on: true, power: 'searching', class: null } as const
  const off = { on: false, power: 'off', class: null } as const

  it('is the owner’s on a switch whose PoE the router sets, changing until the switch follows', () => {
    expect(poeState(sw(true, [3]), 3, on)).toEqual({ on: false, changing: true })
    expect(poeState(sw(true, [3]), 3, off)).toEqual({ on: false, changing: false })
    expect(poeState(sw(true, []), 3, off)).toEqual({ on: true, changing: true })
  })

  it('is as the switch tells it on any other', () => {
    expect(poeState(sw(false, []), 3, off)).toEqual({ on: false, changing: false })
  })
})
