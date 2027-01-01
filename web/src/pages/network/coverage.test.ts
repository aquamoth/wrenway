import { expect, test } from 'vitest'
import { bandsOf, colourOf, guessed, heatOf, knownOf, RAMP, rowsOf, says, signalAt, signalOnAny, unmeasured, type Heat, type Measurement, type Measuring, type Shown, type Signal } from './coverage'
import { toMap, type Laid } from './plans'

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
})

test('every place measured has a signal to show while measuring, on another band if need be', () => {
  const only24 = measured('4', 0.4, [signal('3', '2.4', -52, 'access_point')])
  expect(signalAt(only24, { band: '5' })).toBeUndefined()
  expect(signalOnAny(only24, '5')?.signal_dbm).toBe(-52)
  expect(signalOnAny(PLACES[0], '5')?.signal_dbm).toBe(-45)
})

/** A plan 200 by 100 on the map. */
const PLAN: Laid = { id: 'ground', image: '', x: 0, y: 0, w: 200, h: 100, turns: 0, level: 0 }
/** A point of it, by the parts of its width and height, or of one right over it. */
const on = (x: number, y: number, level = 0) => ({ ...toMap(PLAN, { x, y }), level })
const ap = (x: number, y: number, level = 0) => ({ ...on(x, y, level), side: 200 })

test('what is known of an access point is where it was measured, and where it is placed, on every level', () => {
  const attic: Laid = { ...PLAN, id: 'attic', x: 30, level: 1 }
  const places = [
    { item: { kind: 'infrastructure' as const, id: '3' }, plan: 'attic', x: 0.5, y: 0.5 },
    { item: { kind: 'infrastructure' as const, id: '4' }, plan: null, x: 0.7, y: 0.6 },
  ]
  const known = (shown: Shown) => knownOf([PLAN, attic], PLACES, shown, { plans: [], places })
  const third = { points: [{ ...on(0.2, 0.5), dbm: -45 }, { x: 30, y: 0, level: 1, dbm: -70 }], at: { x: 30, y: 0, level: 1, side: 200 } }
  expect(known({ accessPoint: '3', band: '5' })).toEqual([third])
  expect(known({ band: '5' })).toEqual([third, { points: [{ ...on(0.2, 0.5), dbm: -80 }, { ...on(0.8, 0.5), dbm: -50 }], at: undefined }])
})

test('the bands are those anything was measured on', () => {
  expect(bandsOf(PLACES)).toEqual(['2.4', '5'])
  expect(bandsOf([])).toEqual(['5'])
})

test('a colour runs from deep red to deep green, and no further', () => {
  const hex = (dbm: number) => `#${colourOf(dbm).map((c) => c.toString(16).padStart(2, '0')).join('')}`
  for (const [dbm, colour] of RAMP) expect(hex(dbm)).toBe(colour)
  expect([hex(-120), hex(-10)]).toEqual([RAMP[0][1], RAMP.at(-1)![1]])
  const [red, green] = colourOf(-80)
  expect(red).toBeGreaterThan(green)
})

test('at a measured place the guess is close to what was measured there', () => {
  const points = [{ ...on(0.1, 0.2), dbm: -40 }, { ...on(0.5, 0.5), dbm: -75 }, { ...on(0.9, 0.8), dbm: -60 }]
  for (const at of [undefined, ap(0.1, 0.1)]) {
    const guess = guessed({ points, at }, PLAN)
    for (const p of points) expect(Math.abs(guess(p) - p.dbm)).toBeLessThan(3)
  }
})

test('the signal falls with the distance from where the access point is, where nobody measured too', () => {
  const guess = guessed({ points: [{ ...on(0.3, 0.5), dbm: -55 }], at: ap(0.1, 0.5) }, PLAN)
  const along = [0.1, 0.3, 0.6, 0.95].map((x) => guess(on(x, 0.5)))
  expect(along).toEqual([...along].sort((a, b) => b - a))
  expect(along[3]).toBeLessThan(-70)
  // A plan twice as wide as high: as far down as across is as far away.
  const round = guessed({ points: [{ ...on(0.5, 0.5), dbm: -45 }], at: ap(0.5, 0.5) }, PLAN)
  expect(round(on(0.75, 0.5))).toBeCloseTo(round(on(0.5, 1)), 5)
})

test('the guess learns how fast the signal falls from the places measured', () => {
  const at = ap(0, 0.5)
  const far = (dbm: number) => guessed({ at, points: [{ ...on(0.1, 0.5), dbm: -45 }, { ...on(0.3, 0.5), dbm }, { ...on(0.5, 0.5), dbm: dbm - 8 }] }, PLAN)(on(1, 0.5))
  expect(far(-75)).toBeLessThan(far(-55) - 10)
})

test('a level above has less of the signal than right by the access point, and its places say how much', () => {
  const points = [{ ...on(0.3, 0.5), dbm: -50 }, { ...on(0.7, 0.5), dbm: -62 }]
  const guess = guessed({ points, at: ap(0.1, 0.5) }, PLAN)
  const lost = (x: number) => guess(on(x, 0.5)) - guess(on(x, 0.5, 1))
  expect(lost(0.1)).toBeGreaterThan(10)
  expect(lost(0.9)).toBeGreaterThan(10)
  expect(guess(on(0.5, 0.5, 2))).toBeLessThan(guess(on(0.5, 0.5, 1)) - 10)
  // A floor of concrete: what was measured above at one place goes for the rest of it too.
  const thick = guessed({ points: [...points, { ...on(0.3, 0.5, 1), dbm: -85 }], at: ap(0.1, 0.5) }, PLAN)
  expect(thick(on(0.8, 0.5, 1))).toBeLessThan(guess(on(0.8, 0.5, 1)) - 5)
  expect(Math.abs(thick(on(0.8, 0.5)) - guess(on(0.8, 0.5)))).toBeLessThan(5)
})

test('many places close together are one, their average', () => {
  const many = Array.from({ length: 500 }, (_, i) => ({ ...on(0.5, 0.5), dbm: i % 2 ? -50 : -60 }))
  expect(guessed({ points: many }, PLAN)(on(0.5, 0.5))).toBeCloseTo(-55, 0)
})

test('a jump between two places side by side, as across a wall, shows', () => {
  const guess = guessed({ points: [{ ...on(0.505, 0.5), dbm: -59 }, { ...on(0.535, 0.5), dbm: -74 }] }, PLAN)
  expect(guess(on(0.505, 0.5)) - guess(on(0.535, 0.5))).toBeGreaterThan(8)
})

test('the heatmap covers the whole plan, with the best of the access points everywhere', () => {
  const left = { points: [{ ...on(0.1, 0.5), dbm: -45 }], at: ap(0.1, 0.5) }
  const right = { points: [{ ...on(0.9, 0.5), dbm: -45 }], at: ap(0.9, 0.5) }
  const heat = heatOf(PLAN, [left, right])!
  expect([heat.width, heat.height]).toEqual([96, 48])
  expect(new Set(heat.pixels.filter((_, i) => i % 4 === 3)).size).toBe(1)
  const pixel = (of: Heat, x: number) => [...of.pixels.slice((24 * 96 + x) * 4, (24 * 96 + x) * 4 + 3)]
  expect(pixel(heat, 9)).toEqual(pixel(heat, 86))
  expect(pixel(heatOf(PLAN, [left])!, 86)).not.toEqual(pixel(heat, 86))
  expect(heatOf(PLAN, [])).toBeUndefined()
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
  expect(say(at({ on, place: { ...place, done: false, seconds_left: 12 } }), true)).toBe('Hold still.')
  expect(say(at({ on, place: { ...place, done: true, seconds_left: 0 } }), true)).toBe('Done. Tap the next place.')
})

test('one that is placed on a plan and can be measured, but was nowhere, is to be measured', () => {
  const places = ['3', '5', '6'].map((id) => ({ item: { kind: 'infrastructure' as const, id }, plan: 'ground', x: 0.5, y: 0.5 }))
  const all = [['3', 'Attic', true], ['5', 'Hall', true], ['6', 'Old', false], ['7', 'Loose', true]] as const
  const accessPoints = all.map(([id, name, measurable]) => ({ id, name, measurable }))
  expect(unmeasured(PLACES, { plans: [], places }, accessPoints)).toEqual(['Hall'])
})
