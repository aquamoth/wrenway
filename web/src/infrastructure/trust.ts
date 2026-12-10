// A switch or an access point reached by cable is trusted from the moment the router finds it (#203):
// the bar at the foot of its sheet opens its own settings page (`settingsPage`) where Trust would be.
// One reached over Wi-Fi, an extender or one behind it, waits for the owner's Trust, and so does one
// the owner untrusted (#208): the bar offers Trust in its place (`offersTrust`). Trust goes outward
// from the router, one hop at a time (#170, #175): one behind a switch or an access point nobody
// trusted yet waits for it, and its Trust button says so ("Trust Office switch first"). Its way up is
// the links the router worked out, each from the end nearer the router.
//
// And a word or two for why a check failed, on Check settings itself (`checkFailed`, #194, #199).
import type { Infrastructure, Schemas } from '../api/client'
import { isSetUpByHand } from './InfrastructureRow'

/** Whether the bar offers Trust for `item`: reached over Wi-Fi (#203), or untrusted by the owner (#208). Otherwise it is trusted by cable. */
export function offersTrust(item: Infrastructure): boolean {
  return item.status.over_wifi || item.spec.trusted === false
}

/** Where `item`'s own settings page is, at its address now, if it has one: the owner sets it up by hand there. */
export function settingsPage(item: Infrastructure): string | undefined {
  const address = item.status.ip_address
  return address ? `http://${address}` : undefined
}

/** The switch or access point nobody trusted yet nearest the router on `item`'s way up, if any. */
export function waitsFor(item: Infrastructure, infrastructure: Infrastructure[], links: Schemas['Link'][]): Infrastructure | undefined {
  let blocker: Infrastructure | undefined
  const passed = new Set([item.id])
  for (let id = item.id; ; ) {
    const up = links.find((l) => l.status.ends[1]?.item === id)?.status.ends[0]?.item
    if (!up || passed.has(up)) return blocker
    passed.add(up)
    const above = infrastructure.find((i) => i.id === up)
    if (above && isSetUpByHand(above) && !above.spec.trusted) blocker = above
    id = up
  }
}
/**
 * A word or two on the failed check's button for why it failed (#194): the ports that differ from the
 * steps, or the VLAN the management is to be on (#199). The full why goes to the notification bar.
 */
export function checkFailed(item: Infrastructure): string {
  const failure = item.status.check_failure
  switch (failure?.reason) {
    case 'something_else':
      return 'another device'
    case 'public':
      return 'public on'
    case 'writes':
      return 'can write'
    case 'certificate':
      return 'another certificate'
    case 'password':
      return 'password refused'
    case 'ports': {
      const ports = failure.ports
      if (ports.length === 1) return `port ${ports[0]}`
      return ports.length === 2 ? `ports ${ports.join(', ')}` : `${ports.length} ports`
    }
    case 'management_vlan': {
      const vlan = failure.vlan ?? item.status.hand_setup?.infrastructure_vlan
      return vlan == null ? 'management VLAN' : `VLAN ${vlan}`
    }
    default:
      return 'no answer'
  }
}
