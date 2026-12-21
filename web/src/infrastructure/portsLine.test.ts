import { describe, expect, it } from 'vitest'
import { portsLine } from './portsLine'

describe('the line an adopted switch says of its ports', () => {
  it('is a task under way while the router sets them, not a warning', () => {
    expect(portsLine({ updating: true })).toEqual({ tone: 'updating', text: 'Updating its ports…' })
  })

  it('says why once setting them failed', () => {
    expect(portsLine({ updating: false, failure: "Its model can't turn port 3 off." })).toEqual({
      tone: 'failed',
      text: "Couldn't update its ports: Its model can't turn port 3 off.",
    })
  })

  it('is none once they are as planned', () => {
    expect(portsLine({ updating: false })).toBeNull()
  })
})
