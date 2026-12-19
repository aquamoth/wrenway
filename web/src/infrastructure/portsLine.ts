// The one line an adopted switch's Adoption tab says of its ports, which the router sets to the plan
// itself (#259): being set, a task under way and never a warning; or why setting them failed, in the
// router's words, the anomalies on its ports saying what to do by hand. None once they are as planned.
import type { Schemas } from '../api/client'

export type PortsLine = { tone: 'updating' | 'failed'; text: string }

export function portsLine(ports: Pick<Schemas['PortsStatus'], 'updating' | 'failure'>): PortsLine | null {
  if (ports.failure) return { tone: 'failed', text: `Couldn't update its ports: ${ports.failure}` }
  if (ports.updating) return { tone: 'updating', text: 'Updating its ports…' }
  return null
}
