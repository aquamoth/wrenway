import { expect, test } from 'vitest'
import { bandsOf, between, colourOf, heatOf, pointsOn, RAMP, rowsOf, says, SCALE, signalAt, type Measurement, type Measuring, type Signal } from './coverage'

const signal = (access_point: string, band: Signal['band'], signal_dbm: number, heard_by: Signal['heard_by'] = 'phone'): Signal => ({ access_point, band, signal_dbm, heard_by })
const measured = (id: string, x: number, signals: Signal[], plan = 'ground'): Measurement => ({ id, spot: { plan, x, y: 0.5 }, measured_at: null, signals })

const PLACES = [
  measured('1', 0.2, [signal('3', '5', -45), signal('4', '5', -80), signal('4', '2.4', -60)]),
  measured('2', 0.8, [signal('4', '5', -50, 'access_point')]),
  measured('3', 0.5, [signal('3', '5', -70)], 'attic'),
]

test('the best at a place is the loudest there on that band, and one not measured there is no signal at all', () => {
  expect(signalAt(PLACES[0], { band: '5' })?.access_point).toBe('3')
  expect(signalAt(PLACES[0], { band: '2.4' })?.access_point).toBe('4')
  expect(signalAt(PLACES[1], { accessPoint: '3', band: '5' })).toBeUndefined()
  expect(pointsOn('ground', PLACES, { accessPoint: '3', band: '5' })).toEqual([{ x: 0.2, y: 0.5, dbm: -45 }])
  expect(pointsOn('ground', PLACES, { band: '5' }).map((p) => p.dbm)).toEqual([-45, -50])
})

test('the bands are those anything was measured on', () => {
  expect(bandsOf(PLACES)).toEqual(['2.4', '5'])
  expect(bandsOf([])).toEqual(['5'])
})

test('a colour runs from the lightest to the darkest, and no further', () => {
  const hex = (dbm: number) => `#${colourOf(dbm).map((c) => c.toString(16).padStart(2, '0')).join('')}`
  expect([hex(SCALE.weak), hex(-120)]).toEqual([RAMP[0], RAMP[0]])
  expect([hex(SCALE.strong), hex(-10)]).toEqual([RAMP.at(-1), RAMP.at(-1)])
  expect(hex(-65)).toBe(RAMP[3])
})

test('at a place it is what was measured there, and halfway between two halfway', () => {
  const plan = { w: 200, h: 100 }
  const points = [{ x: 0.25, y: 0.5, dbm: -40 }, { x: 0.75, y: 0.5, dbm: -80 }]
  expect(between(points, plan, 0.25, 0.5).dbm).toBeCloseTo(-40, 1)
  expect(between(points, plan, 0.5, 0.5)).toEqual({ dbm: expect.closeTo(-60, 5), near: expect.closeTo(0.25, 5) })
  // A plan twice as wide as high: as far down as across is as far away.
  expect(between(points, plan, 0.25, 1).near).toBeCloseTo(0.25, 5)
})

test('the heatmap ends a short way beyond its places, and is as wide as its plan', () => {
  const heat = heatOf({ w: 200, h: 100 }, [{ x: 0.1, y: 0.5, dbm: -45 }])!
  expect([heat.width, heat.height]).toEqual([96, 48])
  const alpha = (x: number) => heat.pixels[(24 * 96 + x) * 4 + 3]
  expect(alpha(9)).toBe(230)
  expect(alpha(35)).toBeGreaterThan(0)
  expect(alpha(35)).toBeLessThan(230)
  expect(alpha(45)).toBe(0)
  expect(heatOf({ w: 200, h: 100 }, [])).toBeUndefined()
})

test('each access point has a row, one that was not measured an empty one', () => {
  const rows = rowsOf(PLACES[1], [{ id: '3', name: 'Attic' }, { id: '4', name: 'Hall' }])
  expect(rows.map((r) => [r.name, r.signals.length])).toEqual([['Attic', 0], ['Hall', 1]])
})

test('whoever measures is told the one thing to do now', () => {
  const at = (over: Partial<Measuring>): Measuring => ({ trouble: null, access_points: ['3', '4'], on: null, place: null, ...over })
  const say = (measuring?: Measuring, spot = false) => says(measuring, spot, 'Copper Den', (id) => ({ 3: 'Attic', 4: 'Hall' })[id]!)
  const on = signal('3', '5', -45, 'access_point')
  const place = { spot: { plan: 'ground', x: 0.2, y: 0.5 }, signals: [on] }
  expect(say()).toBe('Finding this phone…')
  expect(say(at({ trouble: 'unknown_device' }))).toBe('Open this page on a phone that is on Copper Den.')
  expect(say(at({ trouble: 'not_on_wifi' }))).toBe('Join Copper Den near Attic or Hall.')
  expect(say(at({ on }))).toBe('Tap where you stand.')
  expect(say(at({ on, place: { ...place, done: false } }), true)).toBe('Hold still.')
  expect(say(at({ on, place: { ...place, done: true } }), true)).toBe('Done. Tap the next place.')
})
