// Where the phone is on the floor plans while someone walks (#523), from what its browser tells of its own
// position (WebXR, useFollowing.ts): plain logic, no browser. Two walks through a real home with an Android
// phone are behind the numbers (docs/development/features.md, "Wi-Fi coverage").
//
// The phone tells how far it moved, in metres, on a map it makes up as it goes. Two taps on the floor plan,
// some way apart, tell how that map lies on the plans. Then:
//
// - **Its map may turn.** A phone that lost track may make a new map, turned against the old one, and later flip
//   between them from one frame to the next. Such a flip is undone here, as the phone didn't move. Where that
//   brings it back to a map that was placed by taps, those count again, so that flips don't add up. A small
//   jump is the phone putting itself right, and is taken as it is.
// - **After losing track for more than a moment nothing is sure**, as the phone may be on a new map: two new
//   taps are asked for. How long a metre is on the plans is known by then.
// - **The height tells the level.**
//
// Seen from above, the phone's x is to the right and its z is down, as on the plans.
import type { Pt } from './layout'

/** Where the phone is on its own map, in metres, and which way it points, in radians clockwise from -z. */
export type Pose = { x: number; y: number; z: number; heading: number }

/** What is asked of whoever walks: to raise the phone so that it sees the room, to tap where they stand, or to walk on first. */
export type Asks = { to: 'look' } | { to: 'tap' } | { to: 'walk'; metres: number }

export type Followed = {
  /** What to do now; nothing while the position is sure. */
  asks?: Asks
  /** Where the phone is on the map, or was last known to be while something is asked. */
  at?: Pt
  /** Which way it points there, in radians clockwise from up; none while something is asked. */
  heading?: number
  level: number
}

/** How far apart the two taps are at least, in metres; later ones needn't tell how long a metre is. */
const APART = { first: 3, again: 2 }
/** How long the phone may lose track before it may be on a new map, in seconds. Single frames did no harm, 11 seconds did. */
const MOMENT = 1
/** How long it may until that is said. */
const BLINK = 0.5
/** How long the page may hear nothing at all, in seconds: a busy phone keeps track meanwhile, one that was put away doesn't. */
const SILENT = 5
/** A jump: faster than anyone walks (m/s), or turns (radians/s), and by more than the phone wavers. */
const JUMPS = { speed: 5, by: 0.2, spin: 10, turn: 0.35 }
/** A jump that is this long, or turns (`JUMPS.turn`), is between two maps. The phone put itself right by 1.1 m at most. */
const FLIPS = 2
/** How near a map's own taps and an undone flip agree on where the phone is when it is on that map again: in metres, and radians. */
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
const middle = (a: Pt, b: Pt): Pt => ({ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 })
/** An angle the short way round. */
const short = (a: number) => Math.atan2(Math.sin(a), Math.cos(a))

/** A tap: where on the plans, and where the phone was on its own map. */
type Tap = { at: Pt; phone: Pt }
/** How the phone's map lies on the plans: `at = by * phone + from`. */
type Fit = { by: Complex; from: Pt }
/** What undoes the flips: a turn, then a step, and one up. */
type Undo = { turn: number; by: Pt; up: number }

/** Follows the phone from `level` on. `now` is always in seconds, by any clock that runs on. */
export function follower(level: number) {
  /** The phone's last position as it told it, and as it is without the flips. */
  let last: { now: number; told: Pose; pose: Pose } | undefined
  /** Since when it has lost track. */
  let lost: number | undefined
  /** What undoes the flips so far. */
  let undo: Undo = { turn: 0, by: { x: 0, y: 0 }, up: 0 }
  let taps: Tap[] = []
  let fit: Fit | undefined
  /** The maps of the phone's that were placed by taps, the first one first. */
  let placed: { undo: Undo; fit: Fit }[] = []
  /** How long a metre is on the plans. */
  let metre: number | undefined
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
    if (back) ({ undo, fit } = back)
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
    /** The phone told where it is at `now`, or that it has lost track. */
    tells(now: number, told: Pose | undefined) {
      if (!told) {
        lost ??= now
        return
      }
      if (last) {
        const seconds = Math.max(now - last.now, 1 / 60)
        const shift = length(minus(flat(told), flat(last.told)))
        const turn = Math.abs(short(told.heading - last.told.heading))
        if (seconds > SILENT || (lost !== undefined && now - lost > MOMENT)) {
          taps = []
          fit = undefined
        } else {
          const jumped = shift > JUMPS.by && shift / seconds > JUMPS.speed
          const spun = turn > JUMPS.turn && turn / seconds > JUMPS.spin
          if (spun || (jumped && (turn > JUMPS.turn || shift > FLIPS))) flip(told, last)
        }
      }
      const pose = undone(told, undo)
      climb(pose.y, last ? now - last.now : 0)
      last = { now, told, pose }
      lost = undefined
      if (fit) sure = onPlans(pose, fit).at
    },

    /** They tapped where they stand, on `on`. Whether that was asked for now. */
    taps(now: number, at: Pt, on: number): boolean {
      if (this.followed(now).asks?.to !== 'tap') return false
      const phone = flat(last!.pose)
      const [first] = taps
      if (first) {
        const [walked, tapped] = [minus(phone, first.phone), minus(at, first.at)]
        if (length(tapped) < 1) return false
        metre ??= length(tapped) / length(walked)
        const by = along(angle(tapped) - angle(walked), metre)
        fit = { by, from: minus(middle(at, first.at), times(by, middle(phone, first.phone))) }
        placed.push({ undo, fit })
      }
      taps = [...taps, { at, phone }]
      level = on
      height = last!.pose.y
      sure = at
      return true
    },

    /** The dot is wrong: they place it from the start again. */
    again() {
      taps = []
      placed = []
      fit = metre = sure = undefined
    },

    followed(now: number): Followed {
      const unsure = !last || now - last.now > SILENT || (lost !== undefined && now - lost > BLINK)
      const asks = (): Asks | undefined => {
        if (unsure) return { to: 'look' }
        if (fit) return undefined
        const left = taps.length ? (metre ? APART.again : APART.first) - length(minus(flat(last!.pose), taps[0].phone)) : 0
        return left > 0 ? { to: 'walk', metres: Math.ceil(left) } : { to: 'tap' }
      }
      const asked = asks()
      return { asks: asked, at: sure, heading: asked || !fit ? undefined : short(onPlans(last!.pose, fit).heading), level }
    },
  }
}

export type Follower = ReturnType<typeof follower>
