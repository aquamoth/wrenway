// How each hub's disc is drawn on the network map, by its model: a known model in its own colours,
// anything else plainly. A model is known by the start of what it says it is (`status.model`, such as
// "Example GS-8 8-port switch"), so one entry covers a model's variants. The router is always the
// Wrenway logotype, whatever it says.
//
// A new model is one entry in `MODELS`. The example switches and access point are the made-up models
// the hardware simulator answers as (docs/development/simulator.md), so a known model shows on a
// computer too.
import type { Node } from './tree'

export type Disc = {
  /** The disc's fill and outline. */
  fill: string
  stroke: string
  /** A switch's arrows and its box's outline, its box, and its ports. */
  ink: string
  box: string
  dots: string
  /** An access point drawn as a puck: a ring round its waves. */
  puck?: boolean
}

/** The router: the logotype's purple (web/public/icon.svg), with a white W on it. */
export const LOGO: Disc = { fill: '#9333ea', stroke: '#7e22ce', ink: '#ffffff', box: '#ffffff', dots: '#ffffff' }

/** Anything the map knows no drawing of. */
export const PLAIN: Disc = { fill: '#f1f5f9', stroke: '#94a3b8', ink: '#64748b', box: '#ffffff', dots: '#64748b' }

/** Known models, by the start of what each says it is. */
export const MODELS: Record<string, Disc> = {
  'Example GS-16': { fill: '#1f2937', stroke: '#111827', ink: '#9ca3af', box: '#0b1220', dots: '#9ca3af' },
  'Example GS-8': { fill: '#e5e7eb', stroke: '#9ca3af', ink: '#6b7280', box: '#f8fafc', dots: '#374151' },
  'Example AP': { ...PLAIN, fill: '#ffffff', puck: true },
}

/** How a hub's disc is drawn: the logotype for the router, its model's where it is known, else plainly. */
export function discOf(node: Pick<Node, 'kind' | 'model'>): Disc {
  if (node.kind === 'appliance') return LOGO
  const model = node.model
  if (!model) return PLAIN
  // The longest that fits, so "Example GS-16" wins over an "Example GS-1".
  const known = Object.keys(MODELS)
    .filter((name) => model.startsWith(name))
    .sort((a, b) => b.length - a.length)[0]
  return known ? MODELS[known] : PLAIN
}
