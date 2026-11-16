// The built-in access groups, in the order they are offered, until the `groups` resource serves
// them (the daily view's groups slice), at which point the pages read them from there instead.
// The ids are the core's (`GroupId` in crates/core/src/state/groups.rs).
export const GROUPS = [
  { id: 'home', name: 'Home', icon: '🏠' },
  { id: 'visitors', name: 'Visitors', icon: '🧳' },
  { id: 'untrusted', name: 'Untrusted', icon: '❔' },
  { id: 'black_hole', name: 'Black hole', icon: '🕳️' },
] as const

export const groupName = (id: string) => GROUPS.find((g) => g.id === id)?.name ?? id
