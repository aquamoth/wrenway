// The live chart's geometry (#386): now at the right, and time on a logarithmic scale to the left of
// it, so what is recent has the most room; speeds on a square-root scale, so small ones show beside
// large ones. Plain logic, no React.
//
// Ten minutes go by the second. A day begins at a minute instead, or the last one would take up what the
// ten minutes show better, and a year at an hour and a half, so its first day has as much room as the
// day's first ten minutes. Each point lately is the minute around it there, or the five minutes.
//
// Its points are tied to slices of time that are always cut at the same moments, each 2^k seconds long
// (`Recording.slice`). A slice opens into its two halves once it is wide enough, which grow out of its
// own point as it widens. So a point only glides along as it ages, and nothing bounces.
import { MINUTE, type Recording, type Speeds } from './recording'

/** How wide a slice is, in pixels, when it opens into its halves. */
const SPLIT = 3
/**
 * How much longer than a slice the readings in it may be. Readings come 1, 3 or 10 seconds apart, a little
 * more or less, so none of those may be at the limit, or slices would open and close by chance: with 1.7
 * the limits are 0.85, 1.7, 3.4, 6.8 and 13.6 seconds.
 */
const OVER = 1.7
/** The longest slices, 2^25 seconds: a year and a bit. */
const LONGEST = 25

const HOUR = 3600
const DAY = 24 * HOUR

/** How far back the chart goes. */
export const RANGES = { '10 min': 10 * MINUTE, Day: DAY, Year: 365 * DAY } as const
export type Range = keyof typeof RANGES

/**
 * How a chart goes, in seconds:
 *
 * - `even`: how long ago its time scale turns from even to logarithmic.
 * - `around`: a slice shorter than this shows as much time around its middle; 0 for each to show its own.
 * - `late`: how long ago its right edge is. The time around the edge is over then, and so is that around
 *   the point after it, which the line goes on to. So no point changes once it is there.
 * - `past`: how far past the edge a slice may start.
 * - `ahead`: how far past it the scale goes on. A slice counts as wide as it is from the start, so it is
 *   open before the edge passes it, or its average until now would show, and move.
 * - `fine`: how long ago slices still open sooner than at `SPLIT`, at the edge at a third of it. A pixel
 *   of a year's first hours is some minutes: there, slices wouldn't be shorter than `around` otherwise.
 */
type Pace = { even: number; around: number; late: number; past: number; ahead: number; fine: number }
const LIVE: Pace = { even: 5, around: 0, late: 0, past: 2, ahead: 3, fine: 0 }
const BY_MINUTE: Pace = { even: MINUTE, around: MINUTE, late: 48, past: 8, ahead: 54, fine: 0 }
const BY_FIVE: Pace = { even: 1.5 * HOUR, around: 5 * MINUTE, late: 7 * MINUTE, past: 130, ahead: 700, fine: 2 * HOUR }
export const paceOf = (max: number): Pace => (max > DAY ? BY_FIVE : max === DAY ? BY_MINUTE : LIVE)

/** Where the plot is in the drawing, in pixels. */
export const EDGE = { left: 34, right: 6, top: 10, bottom: 22 }

/** One point of the chart: where it is, how long before the right edge, each lane's speeds as drawn, and as they are. */
export type Point = { x: number; age: number; drawn: Speeds[]; own: Speeds[] }

/** Where something `age` seconds ago is, in a drawing `width` wide that goes `max` seconds back. */
export function timeScale(width: number, max: number): (age: number) => number {
  const plot = width - EDGE.left - EDGE.right
  const { even, ahead } = paceOf(max)
  const whole = Math.log(1 + max / even)
  // A little after now too: the line goes on past the right edge.
  return (age) => EDGE.left + plot * (1 - Math.log(1 + Math.max(age, -ahead) / even) / whole)
}

/** The points of a chart whose right edge is `now`, or as `late` as its pace says, oldest first. */
export function points(recording: Recording, now: number, x: (age: number) => number, max: number): Point[] {
  const out: Point[] = []
  const first = recording.start
  if (first === undefined) return out
  const { around, late, past, ahead, fine } = paceOf(max)
  // Nearer now while next to nothing is counted, so there is something to see from the start.
  const edge = now - Math.min(late, Math.max(now - first, 0) / 2)
  const oldest = Math.max(edge - max * 1.1, first)
  const walk = (k: number, i: number, from: Point | null, grown: number) => {
    const z = 2 ** k
    const start = i * z
    if (start > edge + past || start + z <= oldest) return
    const own = z < around ? recording.around(start + z / 2, around, now) : recording.slice(k, i, now)
    const middle = start + z / 2
    const at = x(edge - middle)
    const drawn = from ? own.map((s, lane) => between(from.drawn[lane], s, grown)) : own
    const point = { x: from ? mix(from.x, at, grown) : at, age: Math.max(edge - middle, 0), drawn, own }
    const wide = x(Math.max(edge - start - z, -ahead)) - x(edge - start)
    const split = fine ? SPLIT * Math.min(1, (1 + (2 * Math.max(edge - middle, 0)) / fine) / 3) : SPLIT
    // What is known is finer the later it is, so its end says whether its halves have anything to add.
    if (k > 0 && wide >= split && recording.length(Math.min(start + z, now) - 1e-3) <= (z / 2) * OVER) {
      const open = Math.min(1, (wide - split) / split)
      walk(k - 1, 2 * i, point, open)
      walk(k - 1, 2 * i + 1, point, open)
    } else out.push(point)
  }
  const z = 2 ** LONGEST
  for (let i = Math.floor(oldest / z); i * z < edge + past; i++) walk(LONGEST, i, null, 1)
  // Readings far apart, as before anyone watched: the last goes on until the edge.
  const last = out.at(-1)
  if (last && last.x < x(-1)) out.push({ ...last, x: x(-1), age: 0 })
  return out
}

const mix = (a: number, b: number, part: number) => a + (b - a) * part
const between = (a: Speeds, b: Speeds, part: number): Speeds => ({
  received: mix(a.received, b.received, part),
  sent: mix(a.sent, b.sent, part),
  highest: mix(a.highest, b.highest, part),
})

const SECONDS: [number, string][] = [
  [0, 'now'],
  [10, '10 s'],
  [30, '30 s'],
  [MINUTE, '1 min'],
  [3 * MINUTE, '3 min'],
  [10 * MINUTE, '10 min'],
]
const LONGER: [number, string][] = [
  [0, 'now'],
  [MINUTE, '1 min'],
  [10 * MINUTE, '10 min'],
  [HOUR, '1 h'],
  [6 * HOUR, '6 h'],
  [DAY, '1 day'],
  [7 * DAY, '1 week'],
  [30 * DAY, '1 month'],
  [365 * DAY, '1 year'],
]

/** The lines of the time axis, and the label of each that has room for it (at `labelAt`). */
export function timeTicks(width: number, max: number): { x: number; label?: string; labelAt: number }[] {
  const x = timeScale(width, max)
  let free = Infinity
  // The first ones of a year would all be at the edge.
  return (max < DAY ? SECONDS : LONGER).filter(([age]) => age <= max && (age === 0 || age >= paceOf(max).even / 2)).map(([age, label]) => {
    const half = label.length * 3.2
    const labelAt = Math.max(Math.min(x(age), width - EDGE.right - half), EDGE.left + half - 10)
    if (labelAt + half >= free - 6) return { x: x(age), labelAt }
    free = labelAt - half
    return { x: x(age), label, labelAt }
  })
}

const STEPS = [0.1, 0.25, 0.5, 1, 2, 5, 10, 25, 50, 100, 250, 500, 1000, 2500, 5000, 10_000, 25_000]

/** The top of the speed axis, in its unit, for a highest speed of `top`; never below `least`. */
export const topOf = (top: number, least: number): number => STEPS.find((s) => s >= Math.max(top, least)) ?? top

/** Where a speed is in a drawing `height` high whose top is `top`: a square-root scale. */
export function speedScale(height: number, top: number): (speed: number) => number {
  const plot = height - EDGE.top - EDGE.bottom
  return (speed) => EDGE.top + plot * (1 - Math.sqrt(Math.max(speed, 0) / top))
}

/** The speeds the axis has a line for, `top` first, those that would crowd left out. */
export function speedTicks(height: number, top: number): number[] {
  const y = speedScale(height, top)
  const kept = [top]
  for (const s of STEPS.filter((s) => s < top).reverse()) if (y(s) - y(kept[kept.length - 1]) >= 24 && y(0) - y(s) >= 16) kept.push(s)
  return [...kept, 0]
}

const xy = (x: number, y: number) => `${x.toFixed(2)} ${y.toFixed(2)}`

/** A line through the points, each at the speed `of` gives, as an SVG path; empty with no points. */
export function linePath(points: Point[], y: (speed: number) => number, of: (p: Point) => number): string {
  return points.length ? `M${points.map((p) => xy(p.x, y(of(p)))).join('L')}` : ''
}

/** The area under such a line. */
export function areaPath(points: Point[], y: (speed: number) => number, of: (p: Point) => number): string {
  if (!points.length) return ''
  return `${linePath(points, y, of)}L${xy(points[points.length - 1].x, y(0))}L${xy(points[0].x, y(0))}Z`
}

/** How high a layer is at least, in pixels, to be drawn at all. */
const SEEN = 0.5
/** How thick two layers both are at least, in pixels, for a line between them. */
const THICK = 4

/**
 * An area for each layer, on top of one another, the first at the bottom: the top edge is where the
 * whole is on the scale, and each layer has its share of the height under it. Each goes on down behind
 * the ones under it, so nothing shows between them: draw the last first. `seams` is the lines between
 * two layers, only where both are thick, measured across them, so none eats a narrow peak.
 */
export function stackPaths(points: Point[], y: (speed: number) => number, layers: ((p: Point) => number)[]): { areas: string[]; seams: string } {
  if (!points.length) return { areas: layers.map(() => ''), seams: '' }
  const floor = y(0)
  const under = points.map(() => 0)
  const whole = points.map((p) => layers.reduce((sum, of) => sum + of(p), 0))
  const tops = layers.map((of) => points.map((p, n) => ((under[n] += of(p)), floor - (whole[n] ? ((floor - y(whole[n])) * under[n]) / whole[n] : 0))))
  const height = (layer: number, n: number) => (layer ? tops[layer - 1][n] : floor) - tops[layer][n]
  const areas = tops.map((top, layer) => {
    const low = points.map((p, n) => xy(p.x, height(layer, n) >= SEEN ? floor : top[n])).reverse()
    return `M${points.map((p, n) => xy(p.x, top[n])).join('L')}L${low.join('L')}Z`
  })
  const seams = tops.slice(0, -1).flatMap((edge, layer) =>
    points.slice(1).map((p, n) => {
      const least = (of: number) => Math.min(height(of, n), height(of, n + 1))
      const above = tops.findIndex((_, of) => of > layer && Math.max(height(of, n), height(of, n + 1)) >= SEEN)
      const [across, up] = [p.x - points[n].x, edge[n + 1] - edge[n]]
      const thick = above > 0 && (Math.min(least(layer), least(above)) * across) / Math.hypot(across, up) > THICK
      return thick ? `M${xy(points[n].x, edge[n])}L${xy(p.x, edge[n + 1])}` : ''
    }),
  )
  return { areas, seams: seams.join('') }
}

/** How long ago a point of a chart that goes `max` seconds back was, `age` before its right edge, in a few words. */
export function ago(age: number, max: number): string {
  if (max > DAY) {
    // Its edge is some minutes ago itself.
    age += paceOf(max).late
    if (age < 10 * MINUTE) return 'Last 10 minutes'
  } else if (max === DAY) {
    if (age < MINUTE / 2) return 'Last minute'
  } else if (age < 90) return `${Math.round(age)} s ago`
  if (age < 1.5 * HOUR) return `${Math.round(age / 60)} min ago`
  if (age < 2 * DAY) return `${Math.round(age / HOUR)} h ago`
  return `${Math.round(age / DAY)} days ago`
}
