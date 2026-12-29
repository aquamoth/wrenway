// The Wi-Fi as it was measured on the floor plans (#421): which signal counts at each place, and the
// heatmap between them (plain logic, no drawing). The appliance keeps the places
// (`/api/v1/floor-plans`, `measurements`); one heatmap is of one access point, or of the best of them all,
// on one band.
//
// Between places the signal is weighed by how near each is. Beyond them the colour ends a short way out:
// nobody measured there. An access point that isn't among a place's signals wasn't measured there, which
// is no weak signal, so that place gives its heatmap nothing.
import type { Schemas } from '../../api/client'
import type { Laid } from './plans'

export type Measurement = Schemas['Measurement']
export type Signal = Schemas['MeasuredSignal']
export type Band = Schemas['Band']

/** One access point's heatmap, by its id, or that of the best signal at each place. */
export type Shown = { accessPoint?: string; band: Band }

/** A place on a plan with the signal that counts there. */
export type Point = { x: number; y: number; dbm: number }

/** A heatmap as a picture, its colours multiplied by how see-through they are. */
export type Heat = { width: number; height: number; pixels: Uint8Array }

const BANDS: Band[] = ['2.4', '5', '6']

/** The signals the colours run from and to: of no use, and as good as it needs to be. */
export const SCALE = { weak: -85, strong: -45 }
/** One hue, light to dark, evenly spaced over the scale. */
export const RAMP = ['#cde2fb', '#9dc8f7', '#6aabf1', '#338ced', '#2370cd', '#1757ac', '#0e3d7e']
/** How much the heatmap covers the plan under it. */
const COVER = 0.9
/** How many colours a heatmap is across, along the plan's longer side. */
const FINE = 96
/** How far beyond a place the colour goes, as a part of the plan's longer side, and from where it fades. */
const BEYOND = { to: 1 / 3, from: 1 / 5 }

/** The bands anything was measured on, or what it is measured on where nothing was. */
export function bandsOf(measurements: Measurement[]): Band[] {
  const found = BANDS.filter((band) => measurements.some((m) => m.signals.some((s) => s.band === band)))
  return found.length ? found : ['5']
}

/** The signal that counts at a place: the access point's, or the best there; none where it wasn't measured. */
export function signalAt({ signals }: Pick<Measurement, 'signals'>, { accessPoint, band }: Shown): Signal | undefined {
  return signals.filter((s) => s.band === band && (accessPoint === undefined || s.access_point === accessPoint)).sort((a, b) => b.signal_dbm - a.signal_dbm)[0]
}

/** The places on a plan where what is shown was measured. */
export const pointsOn = (plan: string, measurements: Measurement[], shown: Shown): Point[] =>
  measurements.flatMap((m) => {
    const signal = m.spot.plan === plan ? signalAt(m, shown) : undefined
    return signal ? [{ x: m.spot.x, y: m.spot.y, dbm: signal.signal_dbm }] : []
  })

const rgb = (hex: string) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16))
const STOPS = RAMP.map(rgb)

/** The colour of a signal, as red, green and blue. */
export function colourOf(dbm: number): number[] {
  const along = Math.min(1, Math.max(0, (dbm - SCALE.weak) / (SCALE.strong - SCALE.weak))) * (STOPS.length - 1)
  const at = Math.min(STOPS.length - 2, Math.floor(along))
  return STOPS[at].map((c, i) => Math.round(c + (STOPS[at + 1][i] - c) * (along - at)))
}

/** The signal at a part of a plan `w` by `h`, and how far the nearest place is, as a part of its longer side. */
export function between(points: Point[], { w, h }: Pick<Laid, 'w' | 'h'>, x: number, y: number): { dbm: number; near: number } {
  const longer = Math.max(w, h)
  let [sum, weights, near] = [0, 0, Infinity]
  for (const p of points) {
    const away = Math.hypot((p.x - x) * w, (p.y - y) * h) / longer
    // Never quite on it, so that no weight is without end.
    const weight = 1 / Math.max(away, 0.002) ** 3
    sum += p.dbm * weight
    weights += weight
    near = Math.min(near, away)
  }
  return { dbm: sum / weights, near }
}

/** The heatmap of `points` on a plan; none without any. */
export function heatOf(plan: Pick<Laid, 'w' | 'h'>, points: Point[]): Heat | undefined {
  if (!points.length) return undefined
  const longer = Math.max(plan.w, plan.h)
  const [width, height] = [plan.w, plan.h].map((side) => Math.max(2, Math.round((side / longer) * FINE)))
  const pixels = new Uint8Array(width * height * 4)
  for (let row = 0; row < height; row++) {
    for (let column = 0; column < width; column++) {
      const { dbm, near } = between(points, plan, (column + 0.5) / width, (row + 0.5) / height)
      const alpha = COVER * Math.min(1, Math.max(0, (BEYOND.to - near) / (BEYOND.to - BEYOND.from)))
      pixels.set([...colourOf(dbm).map((c) => Math.round(c * alpha)), Math.round(255 * alpha)], (row * width + column) * 4)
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

/** What to do now, in a line, for whoever measures: `spot` once they tapped where they stand, `measuring` as the appliance last answered. */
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

const either = (names: string[]) => (names.length > 1 ? `${names.slice(0, -1).join(', ')} or ${names.at(-1)}` : (names[0] ?? 'an access point'))
