// How each built-in access group looks in the web UI, by the id the appliance gives it (`GroupId` in
// crates/core/src/state/groups.rs): its icon (one of Tabler's, #223, shown while the group has none of
// its own in its spec, drawn by ./GroupIcon.tsx) and the colour of its pill, as on
// prototype/first-boot-journey, and the words its sheet and its devices' sheets say about it, as on
// prototype/daily-phone-ui. Its name is not here: it comes from the appliance (the `groups` topic),
// since names can change. A group whose id isn't here gets the plain look and no words. Plain data,
// no React: the build reads the icons too (src/icons/bundled.ts), to put them in the main bundle.
export type Look = {
  /** Its icon while its spec names none, as a spec names one: `tabler:home`. */
  icon: string
  /** The classes of its pill. */
  pill: string
  /** What the group is for, at the top of its sheet. */
  about?: string
  /** What being in the group means for a device, on the device's sheet, and the classes of that note. */
  forDevice?: { text: string; note: string }
}

const LOOKS: Record<string, Look> = {
  home: { icon: 'tabler:home', pill: 'bg-emerald-100 text-emerald-800' },
  visitors: {
    icon: 'tabler:luggage',
    pill: 'bg-blue-100 text-blue-800',
    about: "For guests' devices.",
  },
  untrusted: {
    icon: 'tabler:shield-question',
    pill: 'bg-amber-100 text-amber-900',
    about: "Where devices the appliance doesn't recognise land. Their internet is slow.",
    forDevice: {
      text: "The appliance doesn't recognise this device. It has slow internet while you decide.",
      note: 'border border-amber-200 bg-amber-50',
    },
  },
  black_hole: {
    icon: 'tabler:spiral',
    pill: 'bg-slate-800 text-white',
    about: 'Its devices seem online to themselves, but every packet is logged and dropped.',
    forDevice: { text: 'Looks online to itself. Every packet is logged and dropped.', note: 'bg-slate-900 text-white' },
  },
}

const PLAIN: Look = { icon: 'tabler:users', pill: 'bg-slate-100 text-slate-600' }

/** How the group with this id looks. */
export const lookOf = (id: string): Look => LOOKS[id] ?? PLAIN

/** Every icon a group shows while its spec names none. */
export const LOOK_ICONS = [...Object.values(LOOKS), PLAIN].map((look) => look.icon)

/** What the grid of connections shows beside the groups: the internet and the router (./Connections.tsx). */
export const CONNECTION_ICONS = { internet: 'tabler:world', router: 'tabler:router' }

/** The icons the picker offers first for an access group, before anything is searched. */
export const LIKELY_GROUP_ICONS = [
  'tabler:users',
  'tabler:user',
  'tabler:home',
  'tabler:mood-kid',
  'tabler:school',
  'tabler:briefcase',
  'tabler:luggage',
  'tabler:device-gamepad-2',
  'tabler:device-tv',
  'tabler:shield-lock',
  'tabler:shield-question',
  'tabler:spiral',
]
