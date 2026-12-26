// What each access group's devices reach, as the router's own rules have it from the start
// (crates/core/src/state/groups.rs, `GroupId::reach` and `GroupId::rate_limit`).

export type Way = 'open' | 'slow' | 'shut'

export interface Group {
  id: 'home' | 'kids' | 'things' | 'visitors' | 'untrusted' | 'black-hole'
  name: string
  color: string
  /** Whose group it is, in one sentence. */
  about: string
  builtIn: boolean
  devices: string[]
  internet: Way
  /** The other devices in the same group. */
  own: Way
  /** The devices of every other group. */
  others: Way
  /** The router's own page. */
  router: Way
}

export const GROUPS: Group[] = [
  {
    id: 'home',
    name: 'Home',
    color: 'var(--color-g-home)',
    about: 'The family’s own computers and phones. They may use the printer and the TV in other groups, and open the router’s page.',
    builtIn: true,
    devices: ['Work laptop', 'My phone', 'Kitchen tablet'],
    internet: 'open',
    own: 'open',
    others: 'open',
    router: 'open',
  },
  {
    id: 'kids',
    name: 'Kids',
    color: 'var(--color-g-kids)',
    about: 'One you make yourself, by typing its name. Give it a bedtime, a pause at dinner, or a code for a friend’s phone.',
    builtIn: false,
    devices: ['Game console', 'Kids’ tablet'],
    internet: 'open',
    own: 'open',
    others: 'shut',
    router: 'shut',
  },
  {
    id: 'things',
    name: 'Things',
    color: 'var(--color-g-things)',
    about: 'Also one of your own: for the TV, the printer and whatever vacuums or heats the house. Home may reach them, and they may not reach Home.',
    builtIn: false,
    devices: ['Living room TV', 'Printer', 'Robot vacuum', 'Heat pump'],
    internet: 'open',
    own: 'open',
    others: 'shut',
    router: 'shut',
  },
  {
    id: 'visitors',
    name: 'Visitors',
    color: 'var(--color-g-visitors)',
    about: 'Good internet for guests, on the same Wi-Fi as everyone else, and nothing let through to the rest of the home.',
    builtIn: true,
    devices: ['Guest phone'],
    internet: 'open',
    own: 'shut',
    others: 'shut',
    router: 'shut',
  },
  {
    id: 'untrusted',
    name: 'Untrusted',
    color: 'var(--color-g-untrusted)',
    about: 'Where anything the router doesn’t know lands by itself: a thin line out, until you say where it belongs.',
    builtIn: true,
    devices: ['Unknown phone'],
    internet: 'slow',
    own: 'shut',
    others: 'shut',
    router: 'shut',
  },
  {
    id: 'black-hole',
    name: 'Black hole',
    color: '#8b84a8',
    about: 'For the device that shouldn’t be here any more. The router doesn’t answer it at all.',
    builtIn: true,
    devices: ['That old camera'],
    internet: 'shut',
    own: 'shut',
    others: 'shut',
    router: 'shut',
  },
]
