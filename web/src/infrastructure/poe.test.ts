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

  it('leaves on and off to the switch beside it, which shows them', () => {
    expect(poeText({ on: true, power: 'searching', class: null }, true)).toBe('')
    expect(poeText({ on: false, power: 'off', class: null }, true)).toBe('')
    expect(poeText({ on: true, power: 'delivering', class: 4 }, true)).toBe('Powering, class 4')
    expect(poeText({ on: true, power: 'fault', class: null }, true)).toBe('Fault')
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
