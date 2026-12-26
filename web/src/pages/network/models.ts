// How each hub's disc is drawn on the network map, and its front panel on its sheet (`faceOf`), by
// its model: a known model in its own colours, anything else plainly. A model is known by the start of
// what it says it is (`status.model`, such as "Example GS-8 8-port switch"), so one entry covers a
// model's variants. The router is always the Wrenway logo, whatever it says, and its panel purple.
//
// A new model is one entry in `MODELS`, and its front panel one in `FACES`. The example switches and
// access point are the made-up models the hardware simulator answers as
// (docs/development/simulator.md), so a known model shows on a computer too.
import type { Node } from './tree'

export type Disc = {
  /** The disc's fill and outline. */
  fill: string
  stroke: string
  /** A switch's arrows and its box's outline (the router's wren too), its box, and its ports. */
  ink: string
  box: string
  dots: string
  /** The outline's width, 1 unless given. */
  ring?: number
  /** An access point drawn as a puck: a ring round its waves. */
  puck?: boolean
}

/** The router: the logo (web/public/icon.svg), a purple wren on its pale ground, in a purple ring. */
export const LOGO: Disc = { fill: '#fbf4e6', stroke: '#9333ea', ink: '#9333ea', box: '#fbf4e6', dots: '#9333ea', ring: 2 }

/** Anything the map knows no drawing of. */
export const PLAIN: Disc = { fill: '#f1f5f9', stroke: '#94a3b8', ink: '#64748b', box: '#ffffff', dots: '#64748b' }

/** Known models, by the start of what each says it is. */
export const MODELS: Record<string, Disc> = {
  'Example GS-16': { fill: '#1f2937', stroke: '#111827', ink: '#9ca3af', box: '#0b1220', dots: '#9ca3af' },
  'Example GS-8': { fill: '#e5e7eb', stroke: '#9ca3af', ink: '#6b7280', box: '#f8fafc', dots: '#374151' },
  'Example AP': { ...PLAIN, fill: '#ffffff', puck: true },
}

/** How a hub's disc is drawn: the logo for the router, its model's where it is known, else plainly. */
export function discOf(node: Pick<Node, 'kind' | 'model'>): Disc {
  if (node.kind === 'appliance') return LOGO
  const known = node.model && knownModel(node.model, MODELS)
  return known ? MODELS[known] : PLAIN
}

/** A hub's front panel, on its sheet: the body, its outline, a free port, and a free port's number. */
export type Face = { body: string; stroke: string; port: string; label: string }

/** The router's: a purple box, the logo's purple darkened. */
export const ROUTER_FACE: Face = { body: '#4c1d95', stroke: '#2e1065', port: '#1e1b4b', label: '#ede9fe' }

/** Anything the map knows no front panel of. */
export const PLAIN_FACE: Face = { body: '#f1f5f9', stroke: '#94a3b8', port: '#475569', label: '#ffffff' }

/** Known models' front panels, by the start of what each says it is. */
export const FACES: Record<string, Face> = {
  'Example GS-16': { body: '#1f2937', stroke: '#111827', port: '#0b1220', label: '#e5e7eb' },
  'Example GS-8': { body: '#e5e7eb', stroke: '#9ca3af', port: '#374151', label: '#f9fafb' },
}

/** How a hub's front panel is drawn: the router's purple box, its model's where it is known, else plainly. */
export function faceOf(node: Pick<Node, 'kind' | 'model'>): Face {
  if (node.kind === 'appliance') return ROUTER_FACE
  const known = node.model && knownModel(node.model, FACES)
  return known ? FACES[known] : PLAIN_FACE
}

/** The longest name in `table` that `model` starts with, so "Example GS-16" wins over an "Example GS-1". */
function knownModel(model: string, table: Record<string, unknown>): string | undefined {
  return Object.keys(table)
    .filter((name) => model.startsWith(name))
    .sort((a, b) => b.length - a.length)[0]
}
