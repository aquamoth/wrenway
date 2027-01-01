// The home's floor plans behind the network map, and where items are placed on it (#419): what the
// appliance keeps (`/api/v1/floor-plans`), as the map draws and changes it (plain logic, no drawing).
// Every change gives a new arrangement; the owner's is a draft until they are done (arranging.ts).
//
// A plan is an image, some way wide on the map, in quarter turns. An item placed on a plan is kept as a
// part of its image's width and height, so it goes along when the plan is moved, resized or turned; one
// placed beside every plan is at a point of the map itself. An item that isn't placed sits by what it
// hangs off (layout.ts).
//
// Each plan is on a level (#519), 0 the ground floor, and one level is looked at at a time (level.ts).
// The levels lie over each other on the map, lined up: a point of it is right above the same one below.
import type { Schemas } from '../../api/client'
import type { Placed, Pt } from './layout'
import type { Node } from './tree'

export type FloorPlans = Schemas['FloorPlans']
type Plan = Schemas['FloorPlan']
type Item = Schemas['PlacedItem']

/** A plan as it lies on the map: its middle, its image's size there before it is turned, and its level. */
export type Laid = { id: string; image: string; x: number; y: number; w: number; h: number; turns: number; level: number }

/** The longer side of a plan as it is added, on the map: as much as the focus shows well at once on a phone. */
const ADDED = 600
/** The room between a plan as it is added and those there already. */
const GAP = 50
/** How wide a plan can be made, as the appliance takes it (`WIDTHS` in crates/core/src/floor_plans/mod.rs). */
const WIDTHS = [100, 100_000] as const

/** Whether the owner arranged anything: the map then stays where it is let go. */
export const arranged = ({ spec }: FloorPlans) => spec.plans.length > 0 || spec.places.length > 0

/** An item of the map as the appliance names it. */
const itemOf = (node: Pick<Node, 'kind' | 'id'>): Item => (node.kind === 'internet' ? { kind: 'internet' } : { kind: node.kind === 'device' ? 'device' : 'infrastructure', id: node.id })

/** A placed item's key on the map (`Node.key`). */
const keyOfItem = (item: Item) => (item.kind === 'internet' ? 'internet' : item.kind === 'device' ? `device:${item.id}` : `item:${item.id}`)

/** The plans, each over those before it. One whose image the appliance lost is left out. */
export function laid({ spec, status }: FloorPlans): Laid[] {
  return spec.plans.flatMap(({ id, image, x, y, width, turns, level }) => {
    const size = status.images.find((i) => i.id === image)
    return size ? [{ id, image, x, y, w: width, h: (width * size.height) / size.width, turns, level }] : []
  })
}

/** The levels there is a plan on, from the lowest. */
export const levelsOf = ({ spec }: FloorPlans) => [...new Set(spec.plans.map((p) => p.level))].sort((a, b) => a - b)

/** The level that is shown where only those with a plan are: the one wanted, or the nearest to it, towards the ground where two are. */
export const nearestLevel = (levels: number[], wanted: number) => [...levels].sort((a, b) => Math.abs(a - wanted) - Math.abs(b - wanted) || Math.abs(a) - Math.abs(b))[0] ?? 0

/** What a level is lined up with: the plans of the nearest one towards the ground that has any. The ground floor has none. */
export function traceOf(plans: Laid[], level: number): Laid[] {
  const towards = plans.map((p) => p.level).filter((l) => (level > 0 ? l >= 0 && l < level : l <= 0 && l > level))
  const nearest = level > 0 ? Math.max(...towards) : Math.min(...towards)
  return plans.filter((p) => p.level === nearest)
}

/** The items placed on a plan of another level, by key. */
export function placedElsewhere({ spec }: FloorPlans, level: number): Set<string> {
  const levels = new Map(spec.plans.map((p) => [p.id, p.level]))
  return new Set(spec.places.filter((p) => p.plan != null && levels.get(p.plan) !== level).map((p) => keyOfItem(p.item)))
}

/** The same, with what sits by them: an item that isn't placed is where what it hangs off is. */
export function elsewhere(floorPlans: FloorPlans, placed: Map<string, Placed>, level: number): Set<string> {
  const own = new Set(floorPlans.spec.places.map((p) => keyOfItem(p.item)))
  const away = placedElsewhere(floorPlans, level)
  // What an item hangs off comes before it.
  for (const [key, { parent }] of placed) if (parent && !own.has(key) && away.has(parent.key)) away.add(key)
  return away
}

/** `p` turned about 0,0, a quarter clockwise `turns` times. */
function turned(p: Pt, turns: number): Pt {
  let { x, y } = p
  for (let i = 0; i < turns % 4; i++) [x, y] = [-y, x]
  return { x, y }
}

/** Where a point of a plan's image is on the map; the point as a part of the image's width and height. */
export function toMap(plan: Laid, part: Pt): Pt {
  const p = turned({ x: (part.x - 0.5) * plan.w, y: (part.y - 0.5) * plan.h }, plan.turns)
  return { x: plan.x + p.x, y: plan.y + p.y }
}

/** The other way round: which part of a plan's image is at a point of the map, beyond 0 to 1 where none is. */
export function toPart(plan: Laid, at: Pt): Pt {
  const p = turned({ x: at.x - plan.x, y: at.y - plan.y }, 4 - plan.turns)
  return { x: p.x / plan.w + 0.5, y: p.y / plan.h + 0.5 }
}

/** A plan's corners on the map, in turn. */
export const corners = (plan: Laid): Pt[] => [{ x: 0, y: 0 }, { x: 1, y: 0 }, { x: 1, y: 1 }, { x: 0, y: 1 }].map((part) => toMap(plan, part))

/** Where each placed item is on the map, by its key. */
export function spots(plans: FloorPlans): Map<string, Pt> {
  const on = new Map(laid(plans).map((plan) => [plan.id, plan]))
  return new Map(
    plans.spec.places.flatMap(({ item, plan, x, y }) => {
      const under = plan == null ? undefined : on.get(plan)
      if (plan != null && !under) return []
      return [[keyOfItem(item), under ? toMap(under, { x, y }) : { x, y }]]
    }),
  )
}

const withSpec = (plans: FloorPlans, spec: Partial<FloorPlans['spec']>): FloorPlans => ({ ...plans, spec: { ...plans.spec, ...spec } })
const withPlan = (plans: FloorPlans, id: string, change: (plan: Plan) => Partial<Plan>) => withSpec(plans, { plans: plans.spec.plans.map((p) => (p.id === id ? { ...p, ...change(p) } : p)) })

/** The topmost plan at a point of the map, and which part of it is there; none beside them all. */
export function planAt(plans: Laid[], at: Pt): { id: string; part: Pt } | undefined {
  const parts = plans.map((plan) => ({ id: plan.id, part: toPart(plan, at) }))
  return parts.reverse().find(({ part }) => part.x >= 0 && part.x <= 1 && part.y >= 0 && part.y <= 1)
}

/** An item is placed at a point of the map: on the topmost plan there on the level, or beside them all. */
export function put(plans: FloorPlans, node: Pick<Node, 'kind' | 'id' | 'key'>, at: Pt, level: number): FloorPlans {
  const on = planAt(laid(plans).filter((p) => p.level === level), at)
  const place = { item: itemOf(node), plan: on?.id ?? null, ...(on?.part ?? { x: at.x, y: at.y }) }
  return withSpec(plans, { places: [...plans.spec.places.filter((p) => keyOfItem(p.item) !== node.key), place] })
}

/** How far an item is moved on its plan before it may be more than placing it better, as a part of the plan's longer side: about its own size. */
const NUDGE = 0.05

/**
 * The switches and access points that are placed elsewhere on a plan than they were, by id. One placed for the
 * first time isn't: it says where it always was. Nor is one whose plan was moved, turned or resized with it.
 */
export function movedOnPlans(before: FloorPlans, after: FloorPlans): string[] {
  const plans = new Map(laid(after).map((plan) => [plan.id, plan]))
  return after.spec.places.flatMap(({ item, plan: on, x, y }) => {
    if (item.kind !== 'infrastructure') return []
    const was = before.spec.places.find((p) => keyOfItem(p.item) === keyOfItem(item))
    if (!was?.plan) return []
    const plan = on ? plans.get(on) : undefined
    const nudged = plan && was.plan === on && Math.hypot((x - was.x) * plan.w, (y - was.y) * plan.h) < NUDGE * Math.max(plan.w, plan.h)
    return nudged ? [] : [item.id]
  })
}

/** An item is placed no longer: it sits by what it hangs off again. */
export const unplace = (plans: FloorPlans, key: string) => withSpec(plans, { places: plans.spec.places.filter((p) => keyOfItem(p.item) !== key) })

export const movePlan = (plans: FloorPlans, id: string, to: Pt) => withPlan(plans, id, () => ({ x: to.x, y: to.y }))
export const turnPlan = (plans: FloorPlans, id: string) => withPlan(plans, id, (p) => ({ turns: (p.turns + 1) % 4 }))

/** A plan's corner (by its place in `corners`) is dragged to a point: the plan keeps its shape, and its far corner stays put. */
export function resizePlan(plans: FloorPlans, id: string, corner: number, to: Pt): FloorPlans {
  const plan = laid(plans).find((p) => p.id === id)
  if (!plan) return plans
  const from = corners(plan)[corner]
  const fixed = corners(plan)[(corner + 2) % 4]
  const [dx, dy] = [from.x - fixed.x, from.y - fixed.y]
  // How far along the diagonal the point is.
  const along = ((to.x - fixed.x) * dx + (to.y - fixed.y) * dy) / (dx * dx + dy * dy)
  const width = Math.min(WIDTHS[1], Math.max(WIDTHS[0], plan.w * along))
  const k = width / plan.w
  return withPlan(plans, id, () => ({ width, x: fixed.x + (dx * k) / 2, y: fixed.y + (dy * k) / 2 }))
}

/** A plan is taken away, and the items on it are placed no longer. */
export const removePlan = (plans: FloorPlans, id: string) => withSpec(plans, { plans: plans.spec.plans.filter((p) => p.id !== id), places: plans.spec.places.filter((p) => p.plan !== id) })

/**
 * A plan is added for an image on a level: the first round 0,0, where the router starts, any other right of
 * those there; the first of a level right over what it is lined up with, as wide on the map.
 */
export function addPlan(plans: FloorPlans, id: string, image: Schemas['FloorPlanImage'], level: number): FloorPlans {
  const all = laid(plans)
  const on = all.filter((p) => p.level === level)
  const under = on.length ? undefined : traceOf(all, level)[0]
  const status = { ...plans.status, images: [...plans.status.images.filter((i) => i.id !== image.id), image] }
  const added = (plan: Pick<Plan, 'x' | 'y' | 'width'>) => ({ ...withSpec(plans, { plans: [...plans.spec.plans, { id, image: image.id, ...plan, turns: 0, level }] }), status })
  if (under) return added({ x: under.x, y: under.y, width: under.turns % 2 ? under.h : under.w })
  const width = image.width >= image.height ? ADDED : (ADDED * image.width) / image.height
  const there = on.flatMap(corners)
  const x = there.length ? Math.max(...there.map((p) => p.x)) + GAP + width / 2 : 0
  const y = there.length ? (Math.min(...there.map((p) => p.y)) + Math.max(...there.map((p) => p.y))) / 2 : 0
  return added({ x, y, width })
}
