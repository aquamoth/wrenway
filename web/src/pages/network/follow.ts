// Where the phone is on the floor plans while someone walks (#523), from what its browser tells of its own
// position (WebXR, useFollowing.ts): plain logic, no browser. Walks through a real home with an Android
// phone are behind the numbers (docs/development/features.md, "Wi-Fi coverage").
//
// The phone tells how far it moved, in metres, on a map it makes up as it goes. Whoever walks says twice where
// they are on the floor plan, some way apart, and that tells how this map lies on the plans. Then:
//
// - **They may correct it at any time.** A small correction is one more place to go by, which makes the whole more
//   exact. A large one says that those before it are wrong: the phone goes there, and the next one turns it.
// - **Its map may turn.** A phone that lost track may make a new map, turned against the old one, and later flip
//   between them from one frame to the next. Such a flip is undone here, as the phone didn't move. Where that
//   brings it back to a map that was placed, those places count again, so that flips don't add up. A small
//   jump is the phone putting itself right, and is taken as it is.
// - **After losing track the phone may be on another map.** Its motion sensor goes on without the camera and tells
//   how far it turned meanwhile, so that a turned map is undone too, for a few seconds of walking on. After
//   longer, or without that sensor after more than a moment, nothing is sure: they are asked twice again. How
//   long a metre is on the plans is known by then.
// - **The height tells the level.**
//
// Seen from above, the phone's x is to the right and its z is down, as on the plans.
import type { Pt } from './layout'

/** Where the phone is on its own map, in metres, and which way it points, in radians clockwise from -z. */
export type Pose = { x: number; y: number; z: number; heading: number }

/** What is asked of whoever walks: to raise the phone so that it sees the room, to say where they stand, or to walk on first, of which they walked a `part`. */
export type Asks = { to: 'look' } | { to: 'place' } | { to: 'walk'; metres: number; part: number }

export type Followed = {
  /** What to do now; nothing while the position is sure. */
  asks?: Asks
  /** Where the phone is on the map, or was last known to be while something is asked. */
  at?: Pt
  /** Which way it points there, in radians clockwise from up; none while something is asked. */
  heading?: number
  level: number
}

/** How far apart the two places are at least, in metres; later ones needn't tell how long a metre is. */
const APART = { first: 3, again: 2 }
/** A correction by more than this, in metres, is a large one. The phone wandered by about half a metre. */
const LARGE = 1.5
/** How many places are gone by: the last ones, as the phone's map wanders. */
const LAST = 4
/** How long the phone may lose track before it may be on a new map, in seconds. Single frames did no harm, 11 seconds did. */
const MOMENT = 1
/** How long it may until that is said. */
const BLINK = 0.5
/** How long it may where its motion sensor tells how it turned meanwhile. */
const SENSED = 5
/** Further than someone walks who has lost track, in metres and metres a second, or turned otherwise than the motion sensor says, in radians: it came back on another map. */
const OTHER = { by: 0.3, speed: 0.6, turn: 0.2 }
/** What is gone by of the time before it lost track, in seconds: how fast they walked, for as long as `WALKS_ON`, and how the sensor lies to the map. */
const BEFORE = 0.8
const WALKS_ON = 1
/** How long the page may hear nothing at all, in seconds: a busy phone keeps track meanwhile, one that was put away doesn't. */
const SILENT = 5
/** A jump: faster than anyone walks (m/s), or turns (radians/s), and by more than the phone wavers. */
const JUMPS = { speed: 5, by: 0.2, spin: 10, turn: 0.35 }
/** Further, or more turned, than whoever walks gets while the phone has lost track for a part of a moment, in seconds: it came back on another map. */
const ASTRAY = { after: 0.15, by: 0.8, turn: 0.8 }
/** A jump that is this long, or turns (`JUMPS.turn`), is between two maps. The phone put itself right by 1.1 m at most. */
const FLIPS = 2
/** How near a map's own places and an undone flip agree on where the phone is when it is on that map again: in metres, and radians. */
const SAME = { by: 2, turn: 0.35 }
/** How far up or down is another level, in metres, and how far one is from the next until the phone has been there. */
const CLIMBS = 1.5
const STOREY = 2.7
/** How far the phone is raised and lowered while it is carried, in metres, and how long until that height counts as the level's, in seconds. */
const CARRIED = 0.6
const SETTLES = 5

/** Complex numbers: a turn and a scale in the plane is one multiplication. */
type Complex = Pt
const times = (a: Complex, b: Complex): Complex => ({ x: a.x * b.x - a.y * b.y, y: a.x * b.y + a.y * b.x })
const plus = (a: Pt, b: Pt): Pt => ({ x: a.x + b.x, y: a.y + b.y })
const minus = (a: Pt, b: Pt): Pt => ({ x: a.x - b.x, y: a.y - b.y })
const along = (angle: number, length = 1): Complex => ({ x: Math.cos(angle) * length, y: Math.sin(angle) * length })
const length = (a: Pt) => Math.hypot(a.x, a.y)
const angle = (a: Complex) => Math.atan2(a.y, a.x)
/** An angle the short way round. */
const short = (a: number) => Math.atan2(Math.sin(a), Math.cos(a))

/** They said where they are: where on the plans, and where the phone was on its own map. */
type Said = { at: Pt; phone: Pt }
/** How the phone's map lies on the plans: `at = by * phone + from`. */
type Fit = { by: Complex; from: Pt }

/** What lies best on all that was said: how far to turn and, where a `metre` isn't known, how long one is. */
function fitted(said: Said[], metre: number | undefined): Fit {
  const middle = (of: (s: Said) => Pt): Pt => ({ x: said.reduce((sum, s) => sum + of(s).x, 0) / said.length, y: said.reduce((sum, s) => sum + of(s).y, 0) / said.length })
  const [at, phone] = [middle((s) => s.at), middle((s) => s.phone)]
  let by: Complex = { x: 0, y: 0 }
  let spread = 0
  for (const s of said) {
    const [p, q] = [minus(s.phone, phone), minus(s.at, at)]
    by = plus(by, times({ x: p.x, y: -p.y }, q))
    spread += length(p) ** 2
  }
  by = along(angle(by), metre ?? length(by) / spread)
  return { by, from: minus(at, times(by, phone)) }
}

/** What undoes the flips: a turn, then a step, and one up. */
type Undo = { turn: number; by: Pt; up: number }

/** Follows the phone from `level` on. `now` is always in seconds, by any clock that runs on. */
export function follower(level: number) {
  /** The phone's last position as it told it, and as it is without the flips. */
  let last: { now: number; told: Pose; pose: Pose } | undefined
  /** The last moments before that, the oldest first, and which way the motion sensor said the phone pointed. */
  let before: { now: number; pose: Pose; facing: number | undefined }[] = []
  /** Since when it has lost track. */
  let lost: number | undefined
  /** What undoes the flips so far. */
  let undo: Undo = { turn: 0, by: { x: 0, y: 0 }, up: 0 }
  let said: Said[] = []
  let fit: Fit | undefined
  /** The maps of the phone's that were placed, the first one first. */
  let placed: { undo: Undo; fit: Fit; said: Said[] }[] = []
  /** How long a metre is on the plans, once the first map tells, and whether that is still the map it is on. */
  let metre: number | undefined
  let first = true
  /** The height the phone is carried at on this level. */
  let height: number | undefined
  /** Where it was when that was last sure. */
  let sure: Pt | undefined

  const undone = (p: Pose, undo: Undo): Pose => {
    const { x, y } = plus(times(along(undo.turn), { x: p.x, y: p.z }), undo.by)
    return { x, y: p.y + undo.up, z: y, heading: p.heading + undo.turn }
  }
  const flat = (p: Pose): Pt => ({ x: p.x, y: p.z })

  const onPlans = (p: Pose, { by, from }: Fit) => ({ at: plus(times(by, flat(p)), from), heading: p.heading + angle(by) })

  /** From one frame to the next the phone is on another map, though it didn't move: `told` is where it was. */
  const flip = (told: Pose, { pose }: { pose: Pose }) => {
    const turn = pose.heading - told.heading
    undo = { turn, by: minus(flat(pose), times(along(turn), flat(told))), up: pose.y - told.y }
    if (!fit) return
    const here = onPlans(pose, fit)
    const back = placed.find((map) => {
      const there = onPlans(undone(told, map.undo), map.fit)
      return length(minus(there.at, here.at)) < SAME.by * metre! && Math.abs(short(there.heading - here.heading)) < SAME.turn
    })
    if (back) ({ undo, fit, said } = back)
  }

  /** What the phone's position would be on the map it was on, if it is on another after losing track; nothing if it is still on that one. Undefined where that can't be told. */
  const meanwhile = (now: number, told: Pose, facing: number | undefined): { other?: Pose } | undefined => {
    const [from, { pose }] = [before[0], last!]
    if (facing === undefined || from?.facing === undefined) return undefined
    const heading = from.pose.heading + short(facing - from.facing)
    const moved = length(minus(flat(told), flat(last!.told)))
    const gone = now - lost!
    if (Math.abs(short(told.heading + undo.turn - heading)) < OTHER.turn && moved < OTHER.by + OTHER.speed * gone) return {}
    const on = last!.now > from.now ? Math.min(gone, WALKS_ON) / (last!.now - from.now) : 0
    // The height is the same on both, but for how the phone was raised or lowered.
    const up = told.y + undo.up
    return { other: { x: pose.x + (pose.x - from.pose.x) * on, y: Math.abs(up - pose.y) < CLIMBS ? up : pose.y, z: pose.z + (pose.z - from.pose.z) * on, heading } }
  }

  const climb = (y: number, seconds: number) => {
    if (height === undefined) return
    const up = y - height
    if (Math.abs(up) > CLIMBS) {
      level += Math.sign(up)
      height += Math.sign(up) * STOREY
    } else if (Math.abs(up) < CARRIED) height += up * Math.min(1, seconds / SETTLES)
  }

  return {
    /** The phone told where it is at `now`, or that it has lost track; and which way its motion sensor says it points, from any beginning. */
    tells(now: number, told: Pose | undefined, facing?: number) {
      if (!told) {
        lost ??= now
        return
      }
      if (last) {
        const seconds = Math.max(now - last.now, 1 / 60)
        const shift = length(minus(flat(told), flat(last.told)))
        const turn = Math.abs(short(told.heading - last.told.heading))
        const astray = lost !== undefined && now - lost > ASTRAY.after && (shift > ASTRAY.by || turn > ASTRAY.turn)
        const known = lost !== undefined && now - lost > ASTRAY.after && now - lost < SENSED ? meanwhile(now, told, facing) : undefined
        if (known) {
          if (known.other) flip(told, { pose: known.other })
        } else if (seconds > SILENT || astray || (lost !== undefined && now - lost > MOMENT)) {
          said = []
          fit = undefined
          first = !metre
          // Perhaps another map, which is then placed beside those before.
          undo = { ...undo }
        } else {
          const jumped = shift > JUMPS.by && shift / seconds > JUMPS.speed
          const spun = turn > JUMPS.turn && turn / seconds > JUMPS.spin
          if (spun || (jumped && (turn > JUMPS.turn || shift > FLIPS))) flip(told, last)
        }
      }
      const pose = undone(told, undo)
      climb(pose.y, last ? now - last.now : 0)
      if (lost !== undefined) before = []
      before = [...before.filter((b) => now - b.now < BEFORE), { now, pose, facing }]
      last = { now, told, pose }
      lost = undefined
      if (fit) sure = onPlans(pose, fit).at
    },

    /** They say that they stand at `at`, on the level `on`. Whether that can be used now. */
    here(now: number, at: Pt, on: number): boolean {
      const { asks } = this.followed(now)
      if (asks && asks.to !== 'place') return false
      const phone = flat(last!.pose)
      if (!fit && said.length && length(minus(at, said[0].at)) < 1) return false
      // One near by says the same again, and better.
      const apart = first ? APART.first : APART.again
      const wrong = fit && said.length > 1 && length(minus(onPlans(last!.pose, fit).at, at)) > LARGE * metre!
      const before = wrong ? [] : said.filter((s) => !fit || length(minus(s.phone, phone)) >= apart)
      said = [...before, { at, phone }].slice(-LAST)
      if (said.length > 1) {
        fit = fitted(said, first ? undefined : metre)
        metre = length(fit.by)
      } else if (fit) fit = { by: fit.by, from: minus(at, times(fit.by, phone)) }
      if (fit) placed = [...placed.filter((map) => map.undo !== undo), { undo, fit, said }]
      level = on
      height = last!.pose.y
      sure = at
      return true
    },

    followed(now: number): Followed {
      const unsure = !last || now - last.now > SILENT || (lost !== undefined && now - lost > BLINK)
      const asks = (): Asks | undefined => {
        if (unsure) return { to: 'look' }
        if (fit) return undefined
        const of = metre ? APART.again : APART.first
        const left = said.length ? of - length(minus(flat(last!.pose), said[0].phone)) : 0
        return left > 0 ? { to: 'walk', metres: Math.ceil(left), part: 1 - left / of } : { to: 'place' }
      }
      const asked = asks()
      return { asks: asked, at: sure, heading: asked || !fit ? undefined : short(onPlans(last!.pose, fit).heading), level }
    },
  }
}

export type Follower = ReturnType<typeof follower>
