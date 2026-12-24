// One picture of a live chart (#386): everything it shows at one moment, worked out from what is
// recorded, for LiveChart.tsx to draw. Plain logic, no React.
import { BITS_IN, type TrafficUnit } from '../ui/trafficUnit'
import { areaPath, linePath, points, RANGES, speedScale, speedTicks, stackPaths, timeScale, timeTicks, topOf, type Point, type Range } from './chart'
import { partIn, type Part } from './groups'
import { DELETED, type Recording, type Speeds } from './recording'

/** What a chart shows: both ways of one device, group or port, or one way of the whole home by access group. */
export type View = { by: 'way' } | { by: 'group'; way: 'received' | 'sent'; parts: Part[] }

export type Setting = { view: View; range: Range; unit: TrafficUnit; width: number; height: number }

export type Frame = {
  setting: Setting
  points: Point[]
  /** The parts there is anything of, in order; empty for one by way. */
  parts: Part[]
  /** Those that carried anything as far back as the chart goes, either way, and how fast each is now; the deleted groups have no speed. */
  listed: { part: Part; speed?: number }[]
  /** The top of the speed axis, on its way to where it should be. */
  top: number
  times: ReturnType<typeof timeTicks>
  speeds: { value: number; y: number }[]
  paths: { highest: string; area: string; received: string; sent: string } | null
  /** From the bottom up, each drawn before the ones under it. */
  layers: { part: Part; path: string }[]
  /** The lines between the layers. */
  seams: string
  /** How fast it is now, in bits per second. */
  now: Said
  /** How fast it was at a point. */
  said: (point: Point) => Said
}

/** What a chart says of one moment: how fast it received and sent, and the highest it received at; or how fast each part was. */
export type Said = Speeds & { parts: number[] }

/** The least the top of the axis is, in bits per second, so next to nothing looks like it. */
const LEAST = 1e6

/** The chart as it is at `now`. `before` is the frame drawn last, for the axis to go on from; none for it to be right at once. */
export function frameAt(recording: Recording, now: number, setting: Setting, before?: Frame): Frame {
  const { view, range, unit, width, height } = setting
  const max = RANGES[range]
  const per = BITS_IN[unit]
  const x = timeScale(width, max)
  const all = points(recording, now, x, max)

  // Which lanes each part is made of: a group deleted since goes with the others.
  const lanes = recording.names
  const parts = view.by === 'group' ? view.parts.filter((p) => lanes.some((lane) => partIn(view.parts, lane) === p.key)) : []
  const made = parts.map((p) => lanes.flatMap((lane, n) => (partIn(view.by === 'group' ? view.parts : [], lane) === p.key ? [n] : [])))
  const way = view.by === 'group' ? view.way : 'received'
  const partOf = (speeds: Speeds[], part: number) => made[part].reduce((sum, lane) => sum + speeds[lane][way], 0)
  const only = (speeds: Speeds[]): Speeds => speeds[0] ?? { received: 0, sent: 0, highest: 0 }

  const seen = all.filter((p) => p.x >= width * 0.02)
  const highest = Math.max(0, ...seen.map((p) => (view.by === 'group' ? parts.reduce((sum, _, n) => sum + partOf(p.drawn, n), 0) : Math.max(only(p.drawn).highest, only(p.drawn).sent))))
  const goal = topOf(highest / per, LEAST / per)
  const same = before && before.setting.unit === unit && before.setting.range === range && before.setting.view.by === view.by
  const top = same && Math.abs(before.top - goal) > goal / 500 ? before.top + (goal - before.top) * 0.15 : goal
  const y = speedScale(height, top * per)

  const stack = stackPaths(all, y, parts.map((_, n) => (p) => partOf(p.drawn, n)))
  const carried = recording.carried(now - max, now)
  const said = (speeds: Speeds[]): Said => ({ ...only(speeds), parts: parts.map((_, n) => partOf(speeds, n)) })
  const latest = said(recording.speeds(now))
  return {
    setting,
    points: all,
    parts,
    listed: parts.map((part, n) => ({ part, speed: part.key === DELETED ? undefined : latest.parts[n] })).filter((_, n) => made[n].some((lane) => carried[lane])),
    top,
    times: timeTicks(width, max),
    speeds: speedTicks(height, goal).map((value) => ({ value, y: y(value * per) })).filter((s) => s.y > 0),
    paths:
      view.by === 'way'
        ? {
            highest: areaPath(all, y, (p) => only(p.drawn).highest),
            area: areaPath(all, y, (p) => only(p.drawn).received),
            received: linePath(all, y, (p) => only(p.drawn).received),
            sent: linePath(all, y, (p) => only(p.drawn).sent),
          }
        : null,
    layers: parts.map((part, n) => ({ part, path: stack.areas[n] })),
    seams: stack.seams,
    now: latest,
    said: (point) => said(point.own),
  }
}
