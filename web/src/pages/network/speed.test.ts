import { describe, expect, it } from 'vitest'
import { speedSaid, speedText } from './speed'

describe('a cable’s speed', () => {
  it('is short on its badge, and in full where it is said', () => {
    expect([10, 100, 1000, 2500, 10000].map(speedText)).toEqual(['10M', '100M', '1G', '2.5G', '10G'])
    expect([100, 1000, 2500].map(speedSaid)).toEqual(['100 Mbit/s', '1 Gbit/s', '2.5 Gbit/s'])
  })
})
