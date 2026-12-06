import { describe, expect, it } from 'vitest'
import { clockTime, movingLine, movingMark, overdueWarning, type Moving } from './moving'

const moving = (overdue: boolean): Moving => ({ subnet: '198.51.100.0/24', router_address: '198.51.100.1', by: '2030-01-07T12:02:30+01:00', overdue })

describe('a device moving to its group', () => {
  it('reads the wall time from the moment, in the appliance’s time zone', () => {
    expect(clockTime('2030-01-07T12:02:30+01:00')).toBe('12:02')
  })
  it('says where it is moving and by when, then that it is still on its old address', () => {
    expect(movingLine(moving(false), 'Visitors')).toBe('Moving to Visitors · new address by 12:02')
    expect(movingLine(moving(true), 'Visitors')).toBe('Still on its old address')
  })
  it('marks it quietly on the map', () => {
    expect(movingMark(moving(false))).toBe('moving, by 12:02')
    expect(movingMark(moving(true))).toBe('not moved')
  })
  it('warns once it is overdue, with the fix', () => {
    expect(overdueWarning('Visitors').why).toContain('Visitors')
    expect(overdueWarning('Visitors').fix).toMatch(/asks for an address again/)
  })
})
