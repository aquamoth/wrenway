// A port's PoE, for the line under a switch's port panel (#237): what it is doing, in a few words, as
// the switch last told it. A port without PoE, or a switch that doesn't tell, has no line.
import type { Schemas } from '../api/client'

export type Poe = Schemas['PortPoe']

/** What a port's PoE is doing: "Powering, class 4", "On", "Off", "Fault". */
export function poeText(poe: Poe): string {
  switch (poe.power) {
    case 'delivering':
      return poe.class == null ? 'Powering' : `Powering, class ${poe.class}`
    case 'searching':
      return 'On'
    case 'off':
      return 'Off'
    case 'fault':
      return 'Fault'
  }
}
