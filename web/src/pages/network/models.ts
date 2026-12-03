// How each item is drawn in the wiring scheme, by its model: a known model as itself (its colours, how
// its ports sit), anything else plainly. A model is known by the start of what it says it is
// (`status.model`, such as "Example GS-8 8-port switch"), so one entry covers a model's variants.
// The router is the box itself, whatever it says.
//
// A new model is one entry in `MODELS`. The two example switches are the made-up models the hardware
// simulator answers as (docs/development/simulator.md), so a known model shows on a computer too.
import type { Node } from './scheme'

export type Look = {
  /** The body's fill and outline, a free port's fill, and the colour of what is written on it. */
  body: string
  stroke: string
  port: string
  label: string
  /** The body's corner radius. */
  rounded: number
  /** How many rows its ports sit in; unless it says, one up to 8 ports, two above. */
  rows?: 1 | 2
}

/** The box Wrenway runs on. */
export const BOX: Look = { body: '#4c1d95', stroke: '#2e1065', port: '#1e1b4b', label: '#ede9fe', rounded: 8 }

/** Anything the scheme knows no drawing of. */
export const PLAIN: Look = { body: '#f8fafc', stroke: '#94a3b8', port: '#475569', label: '#0f172a', rounded: 6 }

/** Known models, by the start of what each says it is. */
export const MODELS: Record<string, Look> = {
  'Example GS-16': { body: '#1f2937', stroke: '#111827', port: '#0b1220', label: '#e5e7eb', rounded: 4, rows: 2 },
  'Example GS-8': { body: '#e5e7eb', stroke: '#9ca3af', port: '#374151', label: '#111827', rounded: 4, rows: 1 },
}

/** How an item is drawn: the box for the router, its model's look where it is known, else plainly. */
export function lookOf(node: Pick<Node, 'kind' | 'model'>): Look {
  if (node.kind === 'appliance') return BOX
  const model = node.model
  if (!model) return PLAIN
  // The longest that fits, so "Example GS-16" wins over an "Example GS-1".
  const known = Object.keys(MODELS)
    .filter((name) => model.startsWith(name))
    .sort((a, b) => b.length - a.length)[0]
  return known ? MODELS[known] : PLAIN
}
