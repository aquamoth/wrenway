import { expect, test } from 'vitest'
import { follower, type Pose } from './follow'
import { poseOf } from './useFollowing'

const pose = (x: number, z: number, more: Partial<Pose> = {}): Pose => ({ x, y: 0, z, heading: 0, ...more })
/** A plan where a metre is 40 long, and up is the way the phone's x goes. */
const onPlan = (x: number, z: number) => ({ x: 300 + 40 * z, y: 200 - 40 * x })
const near = (at: { x: number; y: number } | undefined, x: number, z: number) => {
  expect(at?.x).toBeCloseTo(onPlan(x, z).x, 3)
  expect(at?.y).toBeCloseTo(onPlan(x, z).y, 3)
}

/** Someone who walks with a phone, which tells ten times a second. `map` is what its own map makes of where it really is. */
function walker() {
  const phone = follower(0)
  let now = 0
  let at = pose(0, 0)
  let map = (p: Pose) => p
  const self = {
    phone,
    /** Walks on, a metre a second. */
    to(x: number, z: number, more: Partial<Pose> = {}) {
      const from = at
      const [y, heading] = [more.y ?? from.y, more.heading ?? from.heading]
      const steps = Math.ceil(10 * Math.max(0.1, Math.hypot(x - from.x, z - from.z), Math.abs(y - from.y), Math.abs(heading - from.heading)))
      for (let i = 1; i <= steps; i++) {
        const part = (a: number, b: number) => a + ((b - a) * i) / steps
        at = { x: part(from.x, x), z: part(from.z, z), y: part(from.y, y), heading: part(from.heading, heading) }
        now += 0.1
        phone.tells(now, map(at))
      }
    },
    /** From here on the phone is on a map that is turned a quarter and lies elsewhere, or on its first again. */
    turned: (on: boolean) => {
      map = on ? (p) => ({ x: -p.z + 3, y: p.y, z: p.x - 2, heading: p.heading + Math.PI / 2 }) : (p) => p
    },
    shifted: (by: number) => {
      map = (p) => ({ ...p, x: p.x + by })
    },
    loses: (seconds: number) => {
      phone.tells(now, undefined)
      now += seconds
    },
    /** The page is too busy to hear of anything. */
    stalls: (seconds: number) => {
      now += seconds
    },
    tap: (level = 0) => phone.taps(now, onPlan(at.x, at.z), level),
    get now() {
      return phone.followed(now)
    },
  }
  self.to(0, 0)
  return self
}

/** The same, placed by two taps. */
function placed() {
  const who = walker()
  who.tap()
  who.to(4, 0)
  who.tap()
  return who
}

test('two taps three metres apart tell where the phone is from then on, and which way it points', () => {
  const who = walker()
  expect(follower(0).followed(0).asks).toEqual({ to: 'look' })
  expect(who.now.asks).toEqual({ to: 'tap' })
  expect(who.tap()).toBe(true)
  expect(who.now.asks).toEqual({ to: 'walk', metres: 3 })
  who.to(1.5, 0)
  expect(who.now.asks).toEqual({ to: 'walk', metres: 2 })
  expect(who.tap()).toBe(false)
  who.to(4, 0)
  expect(who.now.asks).toEqual({ to: 'tap' })
  who.tap()
  who.to(4, 3, { heading: Math.PI / 2 })
  expect(who.now.asks).toBeUndefined()
  near(who.now.at, 4, 3)
  // The phone's x is up on the plan.
  expect(who.now.heading).toBeCloseTo(0)
  expect(who.tap()).toBe(false)
})

test('a map that turns from one frame to the next moves nobody, before the second tap as after it', () => {
  const who = walker()
  who.tap()
  who.to(2, 0)
  who.turned(true)
  who.to(4, 0)
  who.tap()
  near(who.now.at, 4, 0)
  who.to(4, 2)
  who.turned(false)
  who.to(1, 1)
  expect(who.now.asks).toBeUndefined()
  // A tenth of a second of the walk goes with each.
  expect(Math.hypot(who.now.at!.x - onPlan(1, 1).x, who.now.at!.y - onPlan(1, 1).y) / 40).toBeLessThan(0.25)
})

test('a small jump is the phone putting itself right', () => {
  const who = placed()
  who.shifted(1)
  who.to(4, 1)
  near(who.now.at, 5, 1)
})

test('a phone that lost track for a moment goes on, and for longer is placed again by two taps', () => {
  const who = placed()
  who.loses(0.7)
  expect(who.now.asks).toEqual({ to: 'look' })
  who.to(4, 1)
  expect(who.now.asks).toBeUndefined()

  who.loses(11)
  expect(who.now.asks).toEqual({ to: 'look' })
  near(who.now.at, 4, 1)
  who.turned(true)
  who.to(4, 1)
  expect(who.now.asks).toEqual({ to: 'tap' })
  who.tap()
  expect(who.now.asks).toEqual({ to: 'walk', metres: 2 })
  who.to(4, 3.1)
  who.tap()
  who.to(0, 3)
  near(who.now.at, 0, 3)

  // Back on its first map, those taps count again.
  who.turned(false)
  who.to(0, 1)
  near(who.now.at, 0, 1)
})

test('a page that is busy for a while loses nothing, and one that was away for long is placed again', () => {
  const who = placed()
  who.stalls(3)
  expect(who.now.asks).toBeUndefined()
  who.to(4, 1)
  near(who.now.at, 4, 1)
  who.stalls(20)
  expect(who.now.asks).toEqual({ to: 'look' })
  who.to(4, 1)
  expect(who.now.asks).toEqual({ to: 'tap' })
})

test('the stairs lead to another level, and a phone held low to none', () => {
  const who = placed()
  who.to(4, 0, { y: -0.7 })
  who.to(0, 0, { y: -0.7 })
  expect(who.now.level).toBe(0)
  who.to(4, 0, { y: 0 })
  who.to(0, 0)
  who.to(3, 0, { y: -2.6 })
  expect(who.now.level).toBe(-1)
  who.to(0, 0)
  who.to(3, 0, { y: 0.1 })
  expect(who.now.level).toBe(0)
  who.to(0, 0, { y: 2.8 })
  expect(who.now.level).toBe(1)
})

test('whoever sees that the dot is wrong places it from the start again', () => {
  const who = placed()
  who.phone.again()
  expect(who.now).toMatchObject({ asks: { to: 'tap' }, at: undefined })
  who.tap(1)
  who.to(0, 0)
  who.tap(1)
  who.to(2, 2)
  near(who.now.at, 2, 2)
  expect(who.now.level).toBe(1)
})

test('which way a phone points is told upright, tilted as it is held, and flat', () => {
  /** Turned to the right by `right`, and its top tilted away by `tilt`. */
  const held = (right: number, tilt: number) => {
    const [s, c, t, u] = [Math.sin(-right / 2), Math.cos(-right / 2), Math.sin(-tilt / 2), Math.cos(-tilt / 2)]
    return poseOf({ position: { x: 1, y: 2, z: 3, w: 1 } as DOMPointReadOnly, orientation: { x: c * t, y: s * u, z: -s * t, w: c * u } as DOMPointReadOnly })
  }
  for (const tilt of [-0.3, 0, 0.8, Math.PI / 2 - 0.01]) for (const right of [0, 1, -2]) expect(held(right, tilt).heading).toBeCloseTo(right)
  expect(held(0, 0)).toMatchObject({ x: 1, y: 2, z: 3 })
})
