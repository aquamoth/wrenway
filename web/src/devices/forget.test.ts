import { describe, expect, it } from 'vitest'
import { forgetQuestion } from './forget'

describe('the question Forget asks', () => {
  it('names the device in its title', () => {
    expect(forgetQuestion('tablet').title).toBe('Forget tablet?')
  })

  it('says that its access group goes and that it comes back as a new one in Untrusted', () => {
    expect(forgetQuestion('tablet').text).toBe(
      'The router forgets its name, its access group and everything else set for it. If it is still connected, or connects again, it comes back as a new device in Untrusted. You can undo this in History.',
    )
  })
})
