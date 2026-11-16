// The built-in access groups, in the order they are offered, until the `groups` resource serves
// them (the daily view's groups slice), at which point the pages read them from there instead.
// The ids are the core's (`GroupId` in crates/core/src/state/groups.rs). `pill` is the colour of
// the group's pill, as in prototype/first-boot-journey.
export const GROUPS = [
  { id: 'home', name: 'Home', icon: '🏠', pill: 'bg-emerald-100 text-emerald-800' },
  { id: 'visitors', name: 'Visitors', icon: '🧳', pill: 'bg-blue-100 text-blue-800' },
  { id: 'untrusted', name: 'Untrusted', icon: '❔', pill: 'bg-amber-100 text-amber-900' },
  { id: 'black_hole', name: 'Black hole', icon: '🕳️', pill: 'bg-slate-800 text-white' },
] as const

export type Group = (typeof GROUPS)[number]

/** A built-in group by its id; `undefined` for any other id. */
export const group = (id: string): Group | undefined => GROUPS.find((g) => g.id === id)

export const groupName = (id: string) => group(id)?.name ?? id
