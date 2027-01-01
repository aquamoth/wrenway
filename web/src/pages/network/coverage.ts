// The Wi-Fi as it was measured on the floor plans (#421): which signal counts at each place, and the
// heatmap between them (plain logic, no drawing). The appliance keeps the places
// (`/api/v1/floor-plans`, `measurements`); one heatmap is of one access point, or of the best of them all,
// on one band.
//
// The heatmap covers the whole plan, so most of it is a guess (`guessed`), made for each access point by
// itself: its signal fades with the distance from where it is placed on the plan, as fast as the places
// measured say, and near each place it is drawn to what was measured there. An access point that isn't
// among a place's signals wasn't measured there, which is no weak signal, so that place says nothing of it.
import type { Schemas } from '../../api/client'
import type { Pt } from './layout'
import type { FloorPlans, Laid } from './plans'

export type Measurement = Schemas['Measurement']
export type Signal = Schemas['MeasuredSignal']
export type Band = Schemas['Band']

/** One access point's heatmap, by its id, or that of the best signal at each place. */
export type Shown = { accessPoint?: string; band: Band }

/** A place on a plan with an access point's signal there. */
export type Point = Pt & { dbm: number }

/** What is known of an access point on a plan: where it was measured, and where it is, if it is placed there. */
export type Known = { points: Point[]; at?: Pt }

/** A heatmap as a picture, its colours multiplied by how see-through they are. */
export type Heat = { width: number; height: number; pixels: Uint8Array }

const BANDS: Band[] = ['2.4', '5', '6']

/** The colours of the signals, from barely reachable to as good as it gets: green, amber and red where a signal's bars are (devices/signal.ts). */
export const RAMP: [dbm: number, colour: string][] = [
  [-90, '#991b1b'],
  [-83, '#dc2626'],
  [-76, '#f97316'],
  [-70, '#facc15'],
  [-63, '#84cc16'],
  [-55, '#16a34a'],
  [-45, '#006b2d'],
]
/** How much the heatmap covers the plan under it. */
const COVER = 0.85
/** How many colours a heatmap is across, along the plan's longer side. */
const FINE = 96

/** The bands anything was measured on, or what it is measured on where nothing was. */
export function bandsOf(measurements: Measurement[]): Band[] {
  const found = BANDS.filter((band) => measurements.some((m) => m.signals.some((s) => s.band === band)))
  return found.length ? found : ['5']
}

/** The signal that counts at a place: the access point's, or the best there; none where it wasn't measured. */
export function signalAt({ signals }: Pick<Measurement, 'signals'>, { accessPoint, band }: Shown): Signal | undefined {
  return signals.filter((s) => s.band === band && (accessPoint === undefined || s.access_point === accessPoint)).sort((a, b) => b.signal_dbm - a.signal_dbm)[0]
}

/** The best signal at a place, on `band` if there is any: every place measured has one. */
export function signalOnAny(measurement: Pick<Measurement, 'signals'>, band: Band): Signal | undefined {
  return [band, ...BANDS].map((band) => signalAt(measurement, { band })).find((signal) => signal)
}

/** What is known of each access point that is shown and was measured on a plan. */
export function knownOn(plan: string, measurements: Measurement[], { accessPoint, band }: Shown, { places }: FloorPlans['spec']): Known[] {
  const known = new Map<string, Point[]>()
  for (const { spot, signals } of measurements) {
    if (spot.plan !== plan) continue
    for (const s of signals) {
      if (s.band !== band || (accessPoint !== undefined && s.access_point !== accessPoint)) continue
      known.set(s.access_point, [...(known.get(s.access_point) ?? []), { x: spot.x, y: spot.y, dbm: s.signal_dbm }])
    }
  }
  return [...known].map(([id, points]) => {
    const place = places.find((p) => p.plan === plan && p.item.kind === 'infrastructure' && p.item.id === id)
    return { points, at: place && { x: place.x, y: place.y } }
  })
}

const STOPS = RAMP.map(([dbm, hex]) => ({ dbm, rgb: [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)) }))

/** The colour of a signal, as red, green and blue. */
export function colourOf(dbm: number): number[] {
  const above = STOPS.findIndex((stop) => stop.dbm >= dbm)
  if (above === 0) return STOPS[0].rgb
  if (above < 0) return STOPS.at(-1)!.rgb
  const [from, to] = [STOPS[above - 1], STOPS[above]]
  const along = (dbm - from.dbm) / (to.dbm - from.dbm)
  return from.rgb.map((c, i) => Math.round(c + (to.rgb[i] - c) * along))
}

/**
 * What the guess takes for granted before anything is measured, in dB, with distances as parts of the plan's
 * longer side: the signal one such side away (`far`) and how much it falls with ten times the distance
 * (`fall`), each give or take its `±`; how much walls and the like shift it, and how far one such shift
 * reaches; how much a measurement is off by itself; and how near an access point it stops rising.
 * `placed` for one whose place on the plan is known, `unplaced` for one that is only known by its signals.
 * They did best on made-up homes (docs/development/features.md, "Wi-Fi coverage").
 */
const PRIOR = {
  placed: { far: -75, farOff: 12, fall: 40, fallOff: 5, shift: 6, reaches: 0.25 },
  unplaced: { far: -65, farOff: 8, fall: 0, fallOff: 0, shift: 15, reaches: 1 },
  off: 2,
  near: 0.1,
}
/**
 * Places closer together than this, with signals as alike as this in dB, are taken as one, their average: a
 * guess from hundreds takes long. Unlike signals side by side have a wall between them, so both count.
 */
const TOGETHER = 1 / 24
const ALIKE = 6

/**
 * The signal anywhere on a plan `w` by `h`, by a part of it, guessed from what is known of one access point:
 * a Gaussian process whose mean falls with the distance.
 */
export function guessed({ points, at }: Known, { w, h }: Pick<Laid, 'w' | 'h'>): (part: Pt) => number {
  const longer = Math.max(w, h)
  const scaled = ({ x, y }: Pt): Pt => ({ x: (x * w) / longer, y: (y * h) / longer })
  const prior = at ? PRIOR.placed : PRIOR.unplaced
  const source = at && scaled(at)
  /** How far off the access point, in tens. */
  const tens = (p: Pt) => (source ? Math.log10(Math.max(PRIOR.near, Math.hypot(p.x - source.x, p.y - source.y))) : 0)
  const mean = (t: number) => prior.far - prior.fall * t
  const alike = (p: Pt, q: Pt, tp: number, tq: number) => prior.shift ** 2 * Math.exp(-Math.hypot(p.x - q.x, p.y - q.y) / prior.reaches) + prior.farOff ** 2 + prior.fallOff ** 2 * tp * tq

  const together = new Map<string, Point[]>()
  for (const point of points) {
    const p = { ...scaled(point), dbm: point.dbm }
    const cell = `${Math.floor(p.x / TOGETHER)} ${Math.floor(p.y / TOGETHER)} ${Math.floor(p.dbm / ALIKE)}`
    together.set(cell, [...(together.get(cell) ?? []), p])
  }
  const average = (of: Point[], key: keyof Point) => of.reduce((sum, p) => sum + p[key], 0) / of.length
  const known = [...together.values()].map((of) => {
    const p = { x: average(of, 'x'), y: average(of, 'y') }
    return { ...p, dbm: average(of, 'dbm'), off: PRIOR.off ** 2 / of.length, tens: tens(p) }
  })
  const weights = solve(
    known.map((p, i) => known.map((q, j) => alike(p, q, p.tens, q.tens) + (i === j ? p.off : 0))),
    known.map((p) => p.dbm - mean(p.tens)),
  )
  return (part) => {
    const p = scaled(part)
    const t = tens(p)
    return known.reduce((sum, q, i) => sum + weights[i] * alike(p, q, t, q.tens), mean(t))
  }
}

/** Solves `a` · x = `b` for a symmetric, positive definite `a` (Cholesky). */
function solve(a: number[][], b: number[]): number[] {
  const n = b.length
  const l = a.map((row) => [...row])
  for (let i = 0; i < n; i++) {
    for (let j = 0; j <= i; j++) {
      for (let k = 0; k < j; k++) l[i][j] -= l[i][k] * l[j][k]
      l[i][j] = i === j ? Math.sqrt(l[i][j]) : l[i][j] / l[j][j]
    }
  }
  const x = [...b]
  for (let i = 0; i < n; i++) {
    for (let k = 0; k < i; k++) x[i] -= l[i][k] * x[k]
    x[i] /= l[i][i]
  }
  for (let i = n - 1; i >= 0; i--) {
    for (let k = i + 1; k < n; k++) x[i] -= l[k][i] * x[k]
    x[i] /= l[i][i]
  }
  return x
}

/** The heatmap over a plan: the best signal at each part of it of the access points that are `known`; none without any. */
export function heatOf(plan: Pick<Laid, 'w' | 'h'>, known: Known[]): Heat | undefined {
  if (!known.length) return undefined
  const guesses = known.map((k) => guessed(k, plan))
  const longer = Math.max(plan.w, plan.h)
  const [width, height] = [plan.w, plan.h].map((side) => Math.max(2, Math.round((side / longer) * FINE)))
  const pixels = new Uint8Array(width * height * 4)
  for (let row = 0; row < height; row++) {
    for (let column = 0; column < width; column++) {
      const part = { x: (column + 0.5) / width, y: (row + 0.5) / height }
      const dbm = Math.max(...guesses.map((guess) => guess(part)))
      pixels.set([...colourOf(dbm).map((c) => Math.round(c * COVER)), Math.round(255 * COVER)], (row * width + column) * 4)
    }
  }
  return { width, height, pixels }
}

export type Row = { id: string; name: string; signals: Signal[] }

/** What was measured at a place, a row for each access point there is, by name: with no signals where it wasn't measured. */
export function rowsOf(measured: Pick<Measurement, 'signals'>, accessPoints: { id: string; name: string }[]): Row[] {
  return accessPoints.map(({ id, name }) => ({ id, name, signals: measured.signals.filter((s) => s.access_point === id) }))
}

export type Measuring = Schemas['Measuring']

/** What to do now, in a line, for whoever measures: `spot` while they stand where they tapped, `measuring` as the appliance last answered. */
export function says(measuring: Measuring | undefined, spot: boolean, wifi: string, nameOf: (id: string) => string): string {
  switch (measuring?.trouble) {
    case 'unknown_device':
      return `Open this page on a phone that is on ${wifi}.`
    case 'no_access_point':
      return 'Adopt an access point that runs OpenWrt.'
    case 'not_on_wifi':
      return `Join ${wifi} near ${either(measuring.access_points.map(nameOf))}.`
  }
  if (spot && measuring?.place?.done) return 'Done. Tap the next place.'
  if (spot) return 'Hold still.'
  return measuring?.on ? 'Tap where you stand.' : 'Finding this phone…'
}

/** Those that are placed on a plan and can be measured, but were nowhere: after one was moved, say. */
export function unmeasured(measurements: Pick<Measurement, 'signals'>[], { places }: FloorPlans['spec'], accessPoints: { id: string; name: string; measurable: boolean }[]): string[] {
  const placed = (id: string) => places.some((p) => p.plan != null && p.item.kind === 'infrastructure' && p.item.id === id)
  return accessPoints.filter(({ id, measurable }) => measurable && placed(id) && !measurements.some((m) => m.signals.some((s) => s.access_point === id))).map((a) => a.name)
}

/** Names in a sentence: "Attic, Hall and Office". */
export const listed = (names: string[], word: 'and' | 'or') => (names.length > 1 ? `${names.slice(0, -1).join(', ')} ${word} ${names.at(-1)}` : names[0])

const either = (names: string[]) => listed(names, 'or') ?? 'an access point'
