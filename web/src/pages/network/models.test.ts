import { describe, expect, it } from 'vitest'
import { discOf, faceOf, FACES, LOGO, MODELS, PLAIN, PLAIN_FACE, ROUTER_FACE } from './models'

describe('how a hub is drawn, by its model', () => {
  it('draws the router as the logotype and its front panel purple, whatever it says it is', () => {
    expect(discOf({ kind: 'appliance', model: 'Example GS-8' })).toBe(LOGO)
    expect(faceOf({ kind: 'appliance' })).toBe(ROUTER_FACE)
  })

  it('knows a model by the start of what it says, the longest name winning', () => {
    expect(discOf({ kind: 'switch', model: 'Example GS-16 16-port switch' })).toBe(MODELS['Example GS-16'])
    expect(faceOf({ kind: 'switch', model: 'Example GS-16 16-port switch' })).toBe(FACES['Example GS-16'])
    expect(faceOf({ kind: 'switch', model: 'Example GS-8 8-port switch' })).toBe(FACES['Example GS-8'])
  })

  it('draws anything else plainly', () => {
    expect(discOf({ kind: 'switch', model: 'Another make' })).toBe(PLAIN)
    expect(faceOf({ kind: 'switch' })).toBe(PLAIN_FACE)
  })
})
