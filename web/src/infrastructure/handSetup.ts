// A reported switch's or access point's hand-setup steps as sentences (plain logic): what the
// router's plan has it set to (`status.hand_setup`), port by role. The RADIUS server's step, with
// the secret to copy, and RADIUS Disconnect's are drawn by the sheet (HandSetupSheet).
import type { Infrastructure } from '../api/client'

/** Numbers as people list them: "1", "1 and 3", "1, 3 and 5". */
export function listed(numbers: number[]): string {
  if (numbers.length < 2) return numbers.join('')
  return `${numbers.slice(0, -1).join(', ')} and ${numbers[numbers.length - 1]}`
}

/** Ports as people name them: "Port 3", "Ports 1, 3 and 5". */
const ports = (numbers: number[]) => `${numbers.length === 1 ? 'Port' : 'Ports'} ${listed(numbers)}`

/** The steps for its ports, in order: trunks, MAC authentication, an access point's Wi-Fi, the LAN untagged. */
export function portSteps(item: Infrastructure): string[] {
  const setup = item.status.hand_setup
  if (!setup) return []
  const wifi = new Set(item.status.ports.filter((p) => p.wifi).map((p) => p.port))
  const vlans = setup.vlans.length ? `, ${setup.vlans.length === 1 ? 'VLAN' : 'VLANs'} ${listed(setup.vlans)} tagged` : ''
  const mab = setup.mab.filter((p) => !wifi.has(p))
  const lines: string[] = []
  if (setup.trunks.length) lines.push(`${ports(setup.trunks)}: trunk. The LAN untagged (VLAN 1)${vlans}.`)
  if (mab.length) lines.push(`${ports(mab)}: MAC authentication (MAB) against the router.`)
  if (setup.mab.some((p) => wifi.has(p))) lines.push('Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router.')
  if (setup.untagged.length) lines.push(`${ports(setup.untagged)}: the LAN untagged, no MAC authentication.`)
  return lines
}
