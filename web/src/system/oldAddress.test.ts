import { describe, expect, it } from 'vitest'
import { countdown } from './oldAddress'

describe('countdown', () => {
  it('shows minutes and seconds under an hour, and hours from an hour up', () => {
    expect(countdown(342)).toBe('5:42')
    expect(countdown(59)).toBe('0:59')
    expect(countdown(3599)).toBe('59:59')
    expect(countdown(3600)).toBe('1:00:00')
    expect(countdown(43_262)).toBe('12:01:02')
  })
})
