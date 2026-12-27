// The switches and access points that wait for the owner's trust (#487), for the Home tab's card: the
// ones to trust first in front, since trust goes outward (#175), and how many of each there are.
import type { Infrastructure } from '../api/client'
import { plural } from '../ui/plural'

/** Those of `infrastructure` that wait for trust, one that waits behind another after the rest. */
export function toTrust(infrastructure: Infrastructure[]): Infrastructure[] {
  const waiting = infrastructure.filter((i) => i.status.needs_trust)
  return [...waiting.filter((i) => !i.status.waits_for), ...waiting.filter((i) => i.status.waits_for)]
}

/** "1 switch to trust", "2 access points to trust", or both: "1 switch and 2 access points to trust". */
export function toTrustTitle(waiting: Infrastructure[]): string {
  const switches = waiting.filter((i) => i.spec.kind === 'switch').length
  const accessPoints = waiting.length - switches
  const counts = [switches > 0 && plural(switches, 'switch', 'switches'), accessPoints > 0 && plural(accessPoints, 'access point')]
  return `${counts.filter(Boolean).join(' and ')} to trust`
}
