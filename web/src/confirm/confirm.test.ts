import { describe, expect, it } from 'vitest'
import { within } from './confirm'

describe('within', () => {
  it('says a window of under two minutes in seconds, and a longer one in minutes', () => {
    expect(within(90)).toBe('90 seconds')
    expect(within(390)).toBe('6½ minutes')
    expect(within(300)).toBe('5 minutes')
  })
})
