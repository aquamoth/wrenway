// Where a switch or an access point is in getting set up (#364): the one thing that decides what its
// sheet says of it, and which actions it offers (InfrastructureSheet, SheetActions). Plain logic, no
// drawing.
//
// - `black_hole`: in the Black hole, whatever else.
// - `untrusted`: nobody trusted it, or the owner untrusted it.
// - `offered`: at its factory settings, the router can adopt it. `waiting`: once something else is
//   done, or known, first. `adopting`, and `failed`, which the owner may try again where the router can.
// - `adopted`: the router sets it up, and keeps it so. `unadopted`: it did, until the owner un-adopted
//   it.
// - `by_hand`: the owner's to set up, whether the owner did yet or not.
import type { Infrastructure } from '../api/client'
import { portsLine } from './portsLine'
import { checkFailed } from './trust'

export type Stage = 'black_hole' | 'untrusted' | 'offered' | 'waiting' | 'adopting' | 'failed' | 'adopted' | 'unadopted' | 'by_hand'

export function stageOf(item: Infrastructure): Stage {
  if (item.spec.black_hole) return 'black_hole'
  if (!item.spec.trusted) return 'untrusted'
  const state = item.status.adoption?.state
  switch (state) {
    case 'offered':
      // One at its factory settings again after a failure the router can pick up from (#258).
      return item.status.adoption?.retry ? 'failed' : 'offered'
    case 'adopting':
    case 'failed':
    case 'adopted':
    case 'unadopted':
      return state
    case 'placing':
    case 'after_another':
      return 'waiting'
    default:
      return 'by_hand'
  }
}

/** Whether the router sets it up, or is to: its own settings are nobody's to fix by hand meanwhile. */
export const isBeforeSetUp = (stage: Stage) => stage === 'offered' || stage === 'waiting' || stage === 'adopting' || stage === 'failed'

/**
 * Whether the router has something to tell of an adopted one by its check: of one whose ports it
 * keeps to the plan itself it has not, since it does what a check would (#259).
 */
export function adoptedCheckFailed(item: Infrastructure): boolean {
  return item.status.adoption?.state === 'adopted' && !item.status.adoption.ports && item.status.check === 'failed'
}

export type SetupLine = { tone: 'plain' | 'good' | 'busy' | 'bad'; text: string }

/** Where it stands, in a list: what it waits for or what went wrong, else whether it is there. */
export function rowLine(item: Infrastructure): SetupLine {
  const stage = item.spec.kind === 'appliance' ? undefined : stageOf(item)
  if (stage === 'black_hole') return { tone: 'plain', text: 'Black hole' }
  if (stage === 'untrusted') return { tone: 'plain', text: 'Not trusted yet' }
  if (!item.status.online) return { tone: 'plain', text: 'Offline' }
  const setup = stage && setupLine(item)
  if (setup && (setup.tone === 'busy' || setup.tone === 'bad' || stage === 'offered' || stage === 'waiting')) return setup
  return { tone: 'good', text: 'Online' }
}

/** How it is set up, in a word or two: the one row of its details that says so, always there. */
export function setupLine(item: Infrastructure): SetupLine {
  switch (stageOf(item)) {
    case 'black_hole':
      return { tone: 'plain', text: 'Black hole' }
    case 'untrusted':
      return { tone: 'plain', text: 'Not trusted' }
    case 'offered':
    case 'waiting':
      return { tone: 'plain', text: 'Not set up' }
    case 'adopting':
      return { tone: 'busy', text: 'Adopting…' }
    case 'failed':
      return { tone: 'bad', text: 'Adoption failed' }
    case 'unadopted':
      return { tone: 'plain', text: 'Un-adopted' }
    case 'adopted': {
      if (item.status.adoption?.upgrade?.upgrading) return { tone: 'busy', text: 'Upgrading…' }
      if (adoptedCheckFailed(item)) return { tone: 'bad', text: `Check failed · ${checkFailed(item)}` }
      const ports = item.status.adoption?.ports
      const line = ports && portsLine(ports)
      if (line?.tone === 'updating') return { tone: 'busy', text: line.text }
      if (line?.tone === 'failed') return { tone: 'bad', text: 'Ports not updated' }
      return { tone: 'good', text: 'Adopted ✓' }
    }
    case 'by_hand':
      if (item.status.check === 'passed') return { tone: 'good', text: 'By hand ✓' }
      if (item.status.check === 'failed') return { tone: 'bad', text: `Check failed · ${checkFailed(item)}` }
      return { tone: 'plain', text: 'Not checked' }
  }
}
