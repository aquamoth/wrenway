// What each access group may connect to (#454), as the grid shows it: a column for each group that connects,
// a row for each thing it may connect to, the groups first, then the internet and the router itself. The Black
// hole is no part of it: nothing reaches it, and it reaches nothing.
import type { Group } from '../api/client'

/** What a group may connect to, as its spec has it. */
export type Reach = Pick<Group['spec'], 'reaches' | 'internet' | 'management'>

/** One row of the grid: another group, the internet, or the router's own pages. */
export type Target = { kind: 'group'; id: string } | { kind: 'internet' } | { kind: 'router' }

/** Why the last group that reaches the router keeps it, in the appliance's words (crates/core/src/rules.rs): keep the two in step. */
export const LAST_ROUTER = 'One access group has to reach the router.'

/** The groups in the grid: every one but the Black hole. */
export const connecting = (groups: Group[]): Group[] => groups.filter((group) => group.id !== 'black_hole')

export const reachOf = ({ spec: { reaches, internet, management } }: Group): Reach => ({ reaches, internet, management })

/** Every row, in order. */
export const targets = (groups: Group[]): Target[] => [
  ...connecting(groups).map(({ id }): Target => ({ kind: 'group', id })),
  { kind: 'internet' },
  { kind: 'router' },
]

/** Whether group `id`, which may connect to `reach`, may connect to `target`. Its own devices always may to each other. */
export function may(id: string, reach: Reach, target: Target): boolean {
  if (target.kind === 'internet') return reach.internet
  if (target.kind === 'router') return reach.management
  return target.id === id || reach.reaches.includes(target.id)
}

/** `reach` with `target` allowed or not. The ids are in the appliance's order, so the two compare the same. */
export function allowed(reach: Reach, target: Target, on: boolean): Reach {
  if (target.kind === 'internet') return { ...reach, internet: on }
  if (target.kind === 'router') return { ...reach, management: on }
  const others = reach.reaches.filter((id) => id !== target.id)
  return { ...reach, reaches: on ? [...others, target.id].sort() : others }
}

/** Why nobody changes this cell: the group's own, and the router's of the last group that reaches it. */
export function locked(groups: Group[], id: string, target: Target): string | undefined {
  if (target.kind === 'group' && target.id === id) return 'Always on'
  const managing = groups.filter((group) => group.spec.management)
  if (target.kind === 'router' && managing.length === 1 && managing[0].id === id) return LAST_ROUTER
}
