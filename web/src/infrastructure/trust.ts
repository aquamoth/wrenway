// Where a switch's or an access point's own settings page is (`settingsPage`), and a word or two for
// why its check failed, on Check settings itself and in its details (`checkFailed`, #194, #199).
import type { Infrastructure } from '../api/client'

/** Where `item`'s own settings page is, at its address now, if it has one: the owner sets it up by hand there. */
export function settingsPage(item: Infrastructure): string | undefined {
  const address = item.status.ip_address
  return address ? `http://${address}` : undefined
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
    case 'pin':
      return 'identity changed'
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
