import { describe, expect, it } from 'vitest'
import type { Infrastructure } from '../api/client'
import { addressStep, listed, portSteps } from './handSetup'

const item = (ports: { port: number; wifi?: boolean }[], setup: { trunks: number[]; mab: number[]; untagged: number[]; disabled?: number[]; extender?: boolean }, kind: 'switch' | 'access_point' = 'switch'): Infrastructure => ({
  id: '1',
  spec: { kind, name: 'hall-switch', black_hole: false, trusted: true },
  status: {
    adoptable: false,
    online: true,
    ports: ports.map(({ port, wifi }) => ({ port, wan: false, wifi: !!wifi })),
    hand_setup: { extender: false, disabled: [], ...setup, vlans: [10, 20, 30, 40], infrastructure_vlan: 99, infrastructure_subnet: '192.168.77.0/24', radius_server: '192.168.77.1', radius_port: 1812, radius_secret: 'abc', disconnect_port: 3799 },
  },
})

describe('the hand-setup steps', () => {
  it('lists numbers as people do', () => {
    expect([listed([]), listed([3]), listed([1, 3]), listed([1, 3, 5])]).toEqual(['', '3', '1 and 3', '1, 3 and 5'])
  })

  it('names each port by its role: trunks, MAC authentication, and the LAN untagged behind an unmanaged switch', () => {
    const ports = [1, 2, 3, 4, 5, 6, 7, 8].map((port) => ({ port }))
    expect(portSteps(item(ports, { trunks: [2, 8], mab: [1, 3, 4, 5, 7], untagged: [6] }))).toEqual([
      'Ports 2 and 8: trunk. The LAN untagged (VLAN 1), VLANs 10, 20, 30 and 40 tagged.',
      'Ports 1, 3, 4, 5 and 7: MAC authentication (MAB) against the router.',
      'Port 6: the LAN untagged, no MAC authentication.',
    ])
  })

  it('has an access point’s Wi-Fi take a VLAN per client', () => {
    expect(portSteps(item([{ port: 1 }, { port: 2, wifi: true }], { trunks: [1], mab: [2], untagged: [] }))).toEqual([
      'Port 1: trunk. The LAN untagged (VLAN 1), VLANs 10, 20, 30 and 40 tagged.',
      'Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router.',
    ])
  })
})

describe('an extender’s hand-setup steps', () => {
  const extender = "Extender mode: join the network's Wi-Fi as its uplink, with the LAN untagged (VLAN 1) and VLANs 10, 20, 30 and 40 tagged carried over it."

  it('joins the Wi-Fi in extender mode instead of a trunk port, with MAC authentication on its own port and a VLAN per Wi-Fi client', () => {
    expect(portSteps(item([{ port: 1 }, { port: 2, wifi: true }], { trunks: [], mab: [1, 2], untagged: [], extender: true }, 'access_point'))).toEqual([
      extender,
      'Port 1: MAC authentication (MAB) against the router.',
      'Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router.',
    ])
  })

  it('says extender mode before its ports are known too', () => {
    expect(portSteps(item([], { trunks: [], mab: [], untagged: [], extender: true }, 'access_point'))).toEqual([extender, 'Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router.'])
  })
})

describe('the hand-setup steps before its ports are known', () => {
  // Not trusted yet, so not read: no port, and no port by role.
  const unread = (kind: 'switch' | 'access_point'): Infrastructure => {
    const it = item([], { trunks: [], mab: [], untagged: [] })
    return { ...it, spec: { ...it.spec, kind, trusted: false } }
  }

  it('says the rule for a switch’s ports: trunks to the router and other switches, the LAN untagged behind an unmanaged switch, MAC authentication on the rest', () => {
    expect(portSteps(unread('switch'))).toEqual([
      'The port toward the router, and every port to another switch or an access point: trunk. The LAN untagged (VLAN 1), VLANs 10, 20, 30 and 40 tagged.',
      'A port with an unmanaged switch behind it: the LAN untagged, no MAC authentication.',
      'Every other port: MAC authentication (MAB) against the router.',
    ])
  })

  it('says the rule for an access point: its port toward the router a trunk, and a VLAN per Wi-Fi client', () => {
    expect(portSteps(unread('access_point'))).toEqual([
      'The port toward the router: trunk. The LAN untagged (VLAN 1), VLANs 10, 20, 30 and 40 tagged.',
      'Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router.',
    ])
  })

  it('has a port to a switch or an access point in the Black hole disabled', () => {
    const ports = [1, 2, 3, 4].map((port) => ({ port }))
    expect(portSteps(item(ports, { trunks: [4], mab: [1, 2], untagged: [], disabled: [3] }))).toEqual([
      'Port 4: trunk. The LAN untagged (VLAN 1), VLANs 10, 20, 30 and 40 tagged.',
      'Ports 1 and 2: MAC authentication (MAB) against the router.',
      'Port 3: disabled.',
    ])
  })
})

describe('the management address’s step', () => {
  const at = (kind: 'switch' | 'access_point', vlan: number | null): Infrastructure => {
    const it = item([], { trunks: [], mab: [], untagged: [] }, kind)
    const subnet = vlan === null ? null : '192.168.61.0/24'
    return { ...it, spec: { ...it.spec, kind }, status: { ...it.status, hand_setup: { ...it.status.hand_setup!, infrastructure_vlan: vlan, infrastructure_subnet: subnet } } }
  }

  it('puts a switch’s management address on the Infrastructure VLAN, left on DHCP', () => {
    expect(addressStep(at('switch', 99))).toBe(
      'Management VLAN: 99, the Infrastructure network (192.168.61.0/24). Leave the switch\'s address on DHCP (recommended): the router hands it one there and keeps track of it. A fixed address in that subnet works too. Set this last: the switch moves off the LAN.',
    )
  })

  it('words it for an access point', () => {
    expect(addressStep(at('access_point', 99))).toContain('Leave the access point\'s address on DHCP (recommended)')
  })

  it('leaves the address on DHCP while the Infrastructure network isn’t picked', () => {
    expect(addressStep(at('switch', null))).toBe('Leave it on DHCP: the router hands it an address and keeps track of it. A fixed address works too.')
  })
})
