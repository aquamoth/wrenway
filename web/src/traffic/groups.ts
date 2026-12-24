// The access groups in a traffic chart (#386, #387): their names, their colours, and what goes with
// none of them. Plain logic, no React.
//
// A group's colour is by its place in the appliance's order, never by how much it uses, so it keeps it
// from chart to chart. The seven were checked for colour-blind readers, each beside the next. None is
// orange, red or green, which mean something else (docs/design/interaction.md: Colour).
import type { Group } from '../api/client'
import { DELETED } from './recording'

/** The switches and access points themselves, as the appliance names them in place of a group. */
export const INFRASTRUCTURE = 'infrastructure'

export const DOWNLOAD = '#257de0'
export const UPLOAD = '#d6458a'
/** Everything together, where nothing tells which group. */
export const ALL = '#1e293b'

const COLOURS = ['#257de0', '#ee7fac', '#6a4ce2', '#00b894', '#77bbff', '#991177', '#777711']
/** Every group past those. */
const MORE = '#334155'

/** One part of a chart by group: which, its name and its colour. */
export type Part = { key: string; name: string; colour: string }

/** Every part a chart by group can have, in the appliance's order: its groups, its switches and access points, and the deleted groups. */
export function partsOf(groups: Group[]): Part[] {
  return [
    ...groups.map((g, n) => ({ key: g.id, name: g.spec.name, colour: COLOURS[n] ?? MORE })),
    { key: INFRASTRUCTURE, name: 'Switches and access points', colour: '#7b8794' },
    { key: DELETED, name: 'Deleted groups', colour: '#bcc6d2' },
  ]
}

/** Which of `parts` something of `group` goes in: a group no longer there is a deleted one. */
export const partIn = (parts: Part[], group: string | null | undefined): string => (group != null && parts.some((p) => p.key === group) ? group : DELETED)
