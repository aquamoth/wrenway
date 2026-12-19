// A switch's or access point's hand-setup steps for its ports as sentences (plain logic): what the
// router's plan has it set to (`status.hand_setup`), port by role. Before its ports by role are known
// (not trusted yet, so not read, #158), the plan has none, and the steps say the rule the roles follow
// instead; and the management address's step. SNMP, the RADIUS server's step, with the secret to
// copy, and RADIUS Disconnect's are drawn by HandSetupSteps.
//
// Whether it can do MAC authentication (MAB) is known only for a few models (#193,
// `hand_setup.mac_authentication`): one known to lack it gets no MAB, RADIUS or RADIUS Disconnect
// step, and a line saying why and what its devices keep (`noMacAuthentication`); for any other model
// the MAB steps hold only if it can do it (`ifMab`), and say what to do if it can't.
import type { Infrastructure } from '../api/client'

/** Numbers as people list them: "1", "1 and 3", "1, 3 and 5". */
export function listed(numbers: number[]): string {
  if (numbers.length < 2) return numbers.join('')
  return `${numbers.slice(0, -1).join(', ')} and ${numbers[numbers.length - 1]}`
}

/** Ports as people name them: "Port 3", "Ports 1, 3 and 5". */
const ports = (numbers: number[]) => `${numbers.length === 1 ? 'Port' : 'Ports'} ${listed(numbers)}`

/** Whether its model is known to lack MAC authentication (#193). */
export const lacksMab = (item: Infrastructure) => item.status.hand_setup?.mac_authentication === 'unsupported'

/** What it is called in a step: "switch" or "access point". */
const what = (item: Infrastructure) => (item.spec.kind === 'access_point' ? 'access point' : 'switch')

/** What a MAB step adds for a model nobody knows can do it: the step holds only if it can, and what to do if not. */
const ifMab = (item: Infrastructure, otherwise: string) => `, if the ${what(item)} supports it. If not: ${otherwise}, and skip the RADIUS steps.`

const wifi = (item: Infrastructure) => `Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router${ifMab(item, 'leave its Wi-Fi on the LAN')}`

/** An extender's way up (#174): the network's Wi-Fi, in place of a trunk port. */
const extenderMode = (vlans: number[]) =>
  `Extender mode: join the network's Wi-Fi as its uplink, with the LAN untagged (VLAN 1)${vlans.length ? ` and ${vlans.length === 1 ? 'VLAN' : 'VLANs'} ${listed(vlans)} tagged` : ''} carried over it.`

/**
 * The steps for its ports, in order: trunks, MAC authentication, an access point's Wi-Fi, the LAN
 * untagged, and those to disable: a switch or an access point in the Black hole is behind (#180). Before its ports by role are known, the rule: the port toward the router and those to
 * other switches and access points trunks, the LAN untagged behind an unmanaged switch, MAC
 * authentication on the rest; an access point's port toward the router a trunk, and its Wi-Fi. An
 * extender joins the network's Wi-Fi in extender mode first, with no trunk. A model known to lack
 * MAC authentication has the LAN untagged wherever another would have it.
 */
export function portSteps(item: Infrastructure): string[] {
  const setup = item.status.hand_setup
  if (!setup) return []
  const noMab = lacksMab(item)
  const vlans = setup.vlans.length ? `, ${setup.vlans.length === 1 ? 'VLAN' : 'VLANs'} ${listed(setup.vlans)} tagged` : ''
  const trunk = `trunk. The LAN untagged (VLAN 1)${vlans}.`
  const radio = noMab ? 'Wi-Fi: the LAN, no VLAN per client.' : wifi(item)
  if (!setup.trunks.length && !setup.mab.length && !setup.untagged.length && !setup.disabled.length) {
    if (setup.extender) return [extenderMode(setup.vlans), radio]
    if (item.spec.kind === 'access_point') return [`The port toward the router: ${trunk}`, radio]
    if (noMab) return [`The port toward the router, and every port to another switch or an access point: ${trunk}`, 'Every other port: the LAN untagged.']
    return [
      `The port toward the router, and every port to another switch or an access point: ${trunk}`,
      'A port with an unmanaged switch behind it: the LAN untagged, no MAC authentication.',
      `Every other port: MAC authentication (MAB) against the router${ifMab(item, 'the LAN untagged')}`,
    ]
  }
  const wifiPorts = new Set(item.status.ports.filter((p) => p.wifi).map((p) => p.port))
  const mab = setup.mab.filter((p) => !wifiPorts.has(p))
  const untagged = setup.untagged.filter((p) => !wifiPorts.has(p))
  const lines: string[] = setup.extender ? [extenderMode(setup.vlans)] : []
  if (setup.trunks.length) lines.push(`${ports(setup.trunks)}: ${trunk}`)
  if (mab.length) lines.push(`${ports(mab)}: MAC authentication (MAB) against the router${ifMab(item, 'the LAN untagged')}`)
  if (setup.mab.some((p) => wifiPorts.has(p))) lines.push(wifi(item))
  if (untagged.length) lines.push(`${ports(untagged)}: the LAN untagged${noMab ? '' : ', no MAC authentication'}.`)
  if (setup.untagged.some((p) => wifiPorts.has(p))) lines.push('Wi-Fi: the LAN, no VLAN per client.')
  if (setup.disabled.length) lines.push(`${ports(setup.disabled)}: disabled.`)
  return lines
}

/**
 * Why a model known to lack MAC authentication has no MAB, RADIUS or RADIUS Disconnect step, and
 * what its devices keep (#193); `undefined` for any other.
 */
export function noMacAuthentication(item: Infrastructure): string | undefined {
  if (!lacksMab(item)) return undefined
  return `This model can't do MAC authentication (MAB), so it needs no RADIUS steps. Its devices keep their group's subnet and rules, but get no group VLAN of their own on this ${what(item)}.`
}

/**
 * The step for its management address: on the Infrastructure network's VLAN (#179), left on DHCP,
 * which is recommended, so the router hands it an address in that network's subnet and keeps track of
 * it. Set last, since it moves the switch or access point off the LAN. While the router hasn't picked
 * the Infrastructure network yet, and for a model managed on the LAN (#292), only DHCP.
 */
export function addressStep(item: Infrastructure): string {
  const setup = item.status.hand_setup
  if (setup?.infrastructure_vlan == null) return 'Leave it on DHCP: the router hands it an address and keeps track of it. A fixed address works too.'
  const kind = what(item)
  const subnet = setup.infrastructure_subnet ? ` (${setup.infrastructure_subnet})` : ''
  return `Management VLAN: ${setup.infrastructure_vlan}, the Infrastructure network${subnet}. Leave the ${kind}'s address on DHCP (recommended): the router hands it one there and keeps track of it. A fixed address in that subnet works too. Set this last: the ${kind} moves off the LAN.`
}
