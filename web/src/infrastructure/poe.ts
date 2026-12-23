// A port's PoE, on a switch's port panel (#237, #337): what it is doing, in a few words, as the switch
// last told it, and the state it is to have. On an adopted switch whose PoE the router sets, that is
// the owner's (`spec.poe_off`), and while the switch hasn't followed yet, it is changing; on any other
// it is as the switch tells it. A port without PoE, or a switch that doesn't tell, has none.
import type { Infrastructure, Schemas } from '../api/client'

export type Poe = Schemas['PortPoe']

/** The PoE a port is to have, and whether the switch is still to follow it. */
export type PoeState = { on: boolean; changing: boolean }

/** `port`'s PoE on `item`, as the switch tells it (`poe`). */
export function poeState(item: Infrastructure, port: number, poe: Poe): PoeState {
  if (!item.status.adoption?.sets_poe) return { on: poe.on, changing: false }
  const on = !item.spec.poe_off.includes(port)
  return { on, changing: on !== poe.on }
}

/**
 * What a port's PoE is doing, in words: "Powering, class 4", "Fault", and "On" or "Off", but beside a
 * switch that shows that already (`toggled`, #364).
 */
export function poeText(poe: Poe, toggled = false): string {
  switch (poe.power) {
    case 'delivering':
      return poe.class == null ? 'Powering' : `Powering, class ${poe.class}`
    case 'searching':
      return toggled ? '' : 'On'
    case 'off':
      return toggled ? '' : 'Off'
    case 'fault':
      return 'Fault'
  }
}
