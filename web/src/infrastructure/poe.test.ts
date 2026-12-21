import { describe, expect, it } from 'vitest'
import { poeText } from './poe'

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
})
