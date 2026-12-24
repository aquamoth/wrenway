import { describe, expect, it } from 'vitest'
import type { Group } from '../api/client'
import { frameAt, type Setting } from './frame'
import { partsOf } from './groups'
import { Recording } from './recording'

const START = 1_900_000_000
const parts = partsOf(['home', 'visitors'].map((id) => ({ id, spec: { name: id } }) as Group))
const series = (group: string | null, received: number) => ({ group, received_bytes: Array(60).fill(received), sent_bytes: Array(60).fill(received / 10), peak_received_bps: Array(60).fill(received * 8), peak_sent_bps: Array(60).fill(0) })
const seconds = { starts: Array.from({ length: 60 }, (_, n) => START + n), seconds: Array(60).fill(1) }
const setting = (over: Partial<Setting>): Setting => ({ view: { by: 'group', way: 'received', parts }, range: '10 min', unit: 'Mbit/s', width: 700, height: 250, ...over })

describe('a frame of the live chart', () => {
  it('has a layer for each group there is anything of, in order, a group since deleted with the deleted ones', () => {
    const recording = new Recording({ ...seconds, series: [series('visitors', 125_000), series('home', 250_000), series('7', 125_000), series(null, 125_000)] }, true)
    const frame = frameAt(recording, START + 58, setting({}))
    expect(frame.layers.map((l) => l.part.name)).toEqual(['home', 'visitors', 'Deleted groups'])
    expect(frame.now.parts).toEqual([2e6, 1e6, 2e6])
    expect(frame.said(frame.points[3]).parts.map(Math.round)).toEqual([2e6, 1e6, 2e6])
    // 5 Mbit/s in all.
    expect(frame.top).toBe(5)
    const sent = frameAt(recording, START + 58, setting({ view: { by: 'group', way: 'sent', parts } }))
    expect(sent.now.parts).toEqual([2e5, 1e5, 2e5])
  })

  it('lists the groups that carried anything as far back as it goes, the same both ways, and the deleted ones without a speed', () => {
    // Visitors and a group since deleted were there two hours ago; the console only sends.
    const old = (group: string | null, bytes: number[]) => ({ group, received_bytes: bytes, sent_bytes: bytes, peak_received_bps: [0, 0], peak_sent_bps: [0, 0] })
    const recording = new Recording({ starts: [START, START + 7200], seconds: [300, 10], series: [old('home', [0, 1000]), old('visitors', [1000, 0]), old(null, [1000, 0])] }, true)
    const listed = (over: Partial<Setting>, now = START + 7208) => frameAt(recording, now, setting(over)).listed.map((l) => [l.part.name, l.speed])
    expect(listed({ range: 'Day' })).toEqual([['home', 800], ['visitors', 0], ['Deleted groups', undefined]])
    expect(listed({ range: 'Day', view: { by: 'group', way: 'sent', parts } })).toEqual([['home', 800], ['visitors', 0], ['Deleted groups', undefined]])
    expect(listed({ range: '10 min' })).toEqual([['home', 800]])
  })

  it('shows both ways of one thing, in the unit asked for', () => {
    const recording = new Recording({ ...seconds, series: [series(null, 12_500_000)] }, false)
    const frame = frameAt(recording, START + 58, setting({ view: { by: 'way' }, unit: 'MB/s' }))
    expect(frame.now).toMatchObject({ received: 1e8, sent: 1e7 })
    expect(frame.top).toBe(25)
    expect(frame.paths!.received).toMatch(/^M[\d. L-]+$/)
  })

  it('moves the axis little by little to a new top', () => {
    const recording = new Recording({ ...seconds, series: [series(null, 125_000)] }, false)
    const one = frameAt(recording, START + 58, setting({ view: { by: 'way' } }))
    for (let n = 0; n < 5; n++) recording.add({ at: START + 61 + n, seconds: 1, bytes: [{ lane: 'only', received: 12_500_000, sent: 0 }] })
    const next = frameAt(recording, START + 63, one.setting, one)
    expect(next.top).toBeGreaterThan(one.top)
    expect(next.top).toBeLessThan(100)
    let at = next
    for (let n = 0; n < 200; n++) at = frameAt(recording, START + 63, one.setting, at)
    expect(at.top).toBe(100)
  })

  it('is an empty chart while nothing is counted', () => {
    const recording = new Recording({ starts: [], seconds: [], series: [] }, true)
    expect(frameAt(recording, START, setting({}))).toMatchObject({ points: [], layers: [], top: 1 })
  })
})
