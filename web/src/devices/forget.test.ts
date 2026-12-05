import { describe, expect, it } from 'vitest'
import { forgetQuestion } from './forget'

describe('the question Forget asks', () => {
  it('names the item in its title', () => {
    expect(forgetQuestion('switch', 'hall-switch').title).toBe('Forget hall-switch?')
    expect(forgetQuestion('device', 'tablet').title).toBe('Forget tablet?')
  })

  it('says, for a device, that its access group goes and that it comes back as a new one in Untrusted', () => {
    expect(forgetQuestion('device', 'tablet').text).toBe(
      'The router forgets its name, its access group and everything else set for it. If it is still connected, or connects again, it comes back as a new device in Untrusted. You can undo this in History.',
    )
  })

  it('says, for a switch or an access point, that its trust goes and that it comes back as a new, untrusted one of its kind', () => {
    expect(forgetQuestion('switch', 'hall-switch').text).toBe(
      'The router forgets its name, its trust and everything else set for it. If it is still connected, or connects again, it comes back as a new, untrusted switch. You can undo this in History.',
    )
    expect(forgetQuestion('access_point', 'Living room AP').text).toBe(
      'The router forgets its name, its trust and everything else set for it. If it is still connected, or connects again, it comes back as a new, untrusted access point. You can undo this in History.',
    )
  })
})
