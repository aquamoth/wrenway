// How each built-in access group looks: its icon and the colour of its pill, by the id the
// appliance gives it (`GroupId` in crates/core/src/state/groups.rs), as in prototype/first-boot-journey.
// Its name is not here: it comes from the appliance (the `groups` topic), since Home can be renamed.
// A group whose id isn't here gets the plain look.
export type Look = { icon: string; pill: string }

const LOOKS: Record<string, Look> = {
  home: { icon: '🏠', pill: 'bg-emerald-100 text-emerald-800' },
  visitors: { icon: '🧳', pill: 'bg-blue-100 text-blue-800' },
  untrusted: { icon: '❔', pill: 'bg-amber-100 text-amber-900' },
  black_hole: { icon: '🕳️', pill: 'bg-slate-800 text-white' },
}

const PLAIN: Look = { icon: '👥', pill: 'bg-slate-100 text-slate-600' }

/** How the group with this id looks. */
export const lookOf = (id: string): Look => LOOKS[id] ?? PLAIN
