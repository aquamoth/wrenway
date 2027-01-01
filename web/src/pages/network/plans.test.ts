import { describe, expect, it } from 'vitest'
import { addPlan as addPlanOn, corners, elsewhere, laid, levelsOf, movedOnPlans, movePlan, nearestLevel, placedElsewhere, put as putOn, removePlan, resizePlan, spots, toMap, toPart, traceOf, turnPlan, unplace, type FloorPlans } from './plans'
import type { Placed } from './layout'
import type { Node } from './tree'

const NONE: FloorPlans = { spec: { plans: [], places: [] }, status: { images: [], measurements: [] } }
const WIDE = { id: 'wide', width: 400, height: 200 }
const TV: Node = { key: 'device:7', id: '7', kind: 'device', name: 'tv', online: true, ports: [], children: [] }
const ROUTER: Node = { ...TV, key: 'item:appliance', id: 'appliance', kind: 'appliance' }
const INTERNET: Node = { ...TV, key: 'internet', id: 'internet', kind: 'internet' }

/** On the ground floor, where nothing else is said. */
const addPlan = (plans: FloorPlans, id: string, image: Parameters<typeof addPlanOn>[2], level = 0) => addPlanOn(plans, id, image, level)
const put = (plans: FloorPlans, node: Parameters<typeof putOn>[1], at: { x: number; y: number }, level = 0) => putOn(plans, node, at, level)

/** Two plans, the ground floor round 0,0 (600 by 300) and the attic right of it. */
const home = addPlan(addPlan(NONE, 'ground', WIDE), 'attic', WIDE)
const planOf = (plans: FloorPlans, id: string) => laid(plans).find((p) => p.id === id)!
const near = (p: { x: number; y: number } | undefined, x: number, y: number) => {
  expect(p!.x).toBeCloseTo(x, 6)
  expect(p!.y).toBeCloseTo(y, 6)
}

describe('floor plans on the map', () => {
  it('adds the first plan round the router, and the next beside it, clear of it', () => {
    expect(planOf(home, 'ground')).toMatchObject({ x: 0, y: 0, w: 600, h: 300 })
    const attic = corners(planOf(home, 'attic'))
    expect(Math.min(...attic.map((p) => p.x))).toBeGreaterThan(300)
  })

  it('finds the same point of the image from the map as the other way round, however it is turned', () => {
    let plans = movePlan(home, 'ground', { x: 30, y: -70 })
    for (let turns = 0; turns < 4; turns++) {
      const plan = planOf(plans, 'ground')
      expect(plan.turns).toBe(turns)
      near(toPart(plan, toMap(plan, { x: 0.2, y: 0.9 })), 0.2, 0.9)
      plans = turnPlan(plans, 'ground')
    }
  })

  it('turns clockwise: the upper left corner goes to the upper right', () => {
    near(toMap(planOf(turnPlan(home, 'ground'), 'ground'), { x: 0, y: 0 }), 150, -300)
  })

  it('takes the items on a plan along as it is moved, turned and resized, and no others', () => {
    const placed = put(put(put(home, TV, { x: 150, y: 75 }), INTERNET, { x: -900, y: 0 }), ROUTER, { x: 1500, y: 0 })
    near(spots(placed).get(TV.key), 150, 75)
    near(spots(movePlan(placed, 'ground', { x: 100, y: 100 })).get(TV.key), 250, 175)
    near(spots(turnPlan(placed, 'ground')).get(TV.key), -75, 150)
    // The lower right corner halfway in: the upper left stays where it is.
    const half = resizePlan(placed, 'ground', 2, { x: 0, y: 0 })
    expect(planOf(half, 'ground').w).toBeCloseTo(300)
    near(corners(planOf(half, 'ground'))[0], -300, -150)
    near(spots(half).get(TV.key), -75, -37.5)
    near(spots(half).get(INTERNET.key), -900, 0)
    near(spots(half).get(ROUTER.key), 1500, 0)
  })

  it('puts an item on the topmost plan where plans overlap, and in one place only', () => {
    const over = movePlan(home, 'attic', { x: 0, y: 0 })
    const placed = put(put(over, TV, { x: 5000, y: 0 }), TV, { x: 10, y: 10 })
    expect(placed.spec.places).toHaveLength(1)
    expect(placed.spec.places[0]).toMatchObject({ item: { kind: 'device', id: '7' }, plan: 'attic' })
  })

  it('unplaces an item, and with a plan every item on it', () => {
    const placed = put(put(home, TV, { x: 0, y: 0 }), INTERNET, { x: -900, y: 0 })
    expect([...spots(unplace(placed, TV.key)).keys()]).toEqual([INTERNET.key])
    expect([...spots(removePlan(placed, 'ground')).keys()]).toEqual([INTERNET.key])
    expect(removePlan(placed, 'ground').spec.plans.map((p) => p.id)).toEqual(['attic'])
  })

  it('never makes a plan so small that its corners can’t be told apart', () => {
    expect(planOf(resizePlan(home, 'ground', 2, { x: -5000, y: -5000 }), 'ground').w).toBe(100)
  })
})

describe('the levels of a home', () => {
  const on = (...levels: number[]) => levels.reduce((plans, level) => addPlan(plans, `on ${level}`, WIDE, level), NONE)
  const trace = (plans: FloorPlans, level: number) => traceOf(laid(plans), level).map((p) => p.level)

  it('are lined up with the nearest towards the ground that has a plan', () => {
    const plans = on(0, -3)
    expect(trace(plans, -2)).toEqual([0])
    expect(trace(plans, -4)).toEqual([-3])
    expect(trace(plans, 1)).toEqual([0])
    expect(trace(plans, 2)).toEqual([0])
    expect(trace(addPlan(plans, 'first', WIDE, 1), 2)).toEqual([1])
    expect(trace(plans, 0)).toEqual([])
    expect(trace(on(1, -1), 0)).toEqual([])
    expect(trace(on(1), -1)).toEqual([])
  })

  it('begin right over what they are lined up with, as wide, and the next plan beside the first', () => {
    const plans = addPlan(turnPlan(movePlan(on(0), 'on 0', { x: 40, y: 20 }), 'on 0'), 'first', { ...WIDE, height: 400 }, 1)
    expect(planOf(plans, 'first')).toMatchObject({ x: 40, y: 20, w: 300, level: 1 })
    const beside = corners(planOf(addPlan(plans, 'second', WIDE, 1), 'second'))
    expect(Math.min(...beside.map((p) => p.x))).toBeGreaterThan(40 + 150)
  })

  it('hold the items put there, also right over another', () => {
    const plans = put(put(put(on(0, 1), TV, { x: 0, y: 0 }, 1), ROUTER, { x: 0, y: 0 }), INTERNET, { x: 5000, y: 0 }, 1)
    expect(plans.spec.places.map((p) => p.plan)).toEqual(['on 1', 'on 0', null])
    expect([...placedElsewhere(plans, 0)]).toEqual([TV.key])
    expect([...placedElsewhere(plans, 1)]).toEqual([ROUTER.key])
  })

  it('an item that isn’t placed is where what it hangs off is', () => {
    const plans = put(on(0, 1), ROUTER, { x: 0, y: 0 })
    const placed = new Map<string, Placed>([
      [ROUTER.key, { node: ROUTER, x: 0, y: 0 } as Placed],
      [TV.key, { node: TV, parent: ROUTER, x: 9, y: 0 } as Placed],
    ])
    expect([...elsewhere(plans, placed, 1)]).toEqual([ROUTER.key, TV.key])
    expect([...elsewhere(plans, placed, 0)]).toEqual([])
    expect([...elsewhere(put(plans, TV, { x: 0, y: 0 }, 1), placed, 1)]).toEqual([ROUTER.key])
  })

  it('looked at are those with a plan, the nearest to the one wanted', () => {
    expect(levelsOf(on(0, 2, -3, 2))).toEqual([-3, 0, 2])
    expect(nearestLevel([-3, 0, 2], 5)).toBe(2)
    expect(nearestLevel([-3, 0, 2], 1)).toBe(0)
    expect(nearestLevel([1], 0)).toBe(1)
    expect(nearestLevel([], 4)).toBe(0)
  })
})

describe('an access point placed elsewhere', () => {
  const HALL = { kind: 'access_point' as const, id: '4', key: 'item:4' }
  const at = (plans: FloorPlans, x: number, y: number) => put(plans, HALL, toMap(planOf(plans, 'ground'), { x, y }))
  const there = at(home, 0.3, 0.5)

  it('moved when it is on another spot, or another plan', () => {
    expect(movedOnPlans(there, at(there, 0.6, 0.5))).toEqual(['4'])
    expect(movedOnPlans(there, put(there, HALL, planOf(there, 'attic')))).toEqual(['4'])
  })

  it('did not when it was only nudged, placed for the first time, or taken along by its plan', () => {
    expect(movedOnPlans(there, at(there, 0.32, 0.5))).toEqual([])
    expect(movedOnPlans(home, there)).toEqual([])
    expect(movedOnPlans(there, turnPlan(movePlan(there, 'ground', { x: 500, y: 90 }), 'ground'))).toEqual([])
    expect(movedOnPlans(there, removePlan(there, 'ground'))).toEqual([])
  })
})
