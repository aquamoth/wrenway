import { describe, expect, it } from 'vitest'
import { bars, dbmText } from './signal'

describe('a Wi-Fi signal', () => {
  it('fills four bars from −55 dBm up, three from −65, two from −75, and one below', () => {
    expect([-30, -55, -56, -65, -66, -75, -76, -90].map(bars)).toEqual([4, 4, 3, 3, 2, 2, 1, 1])
  })

  it('reads with a real minus sign', () => {
    expect(dbmText(-62)).toBe('−62 dBm')
  })
})
