// The size of each item on the network map, at full size, and how a line is drawn (plain logic, no
// drawing), as the #161 prototype settled. The router and every switch and access point is a round
// hub, wide enough that an interface circle for each port in use spaces out round its rim. An inferred
// switch is a small ring, a device its icon, the Internet a globe.
import type { Attach, Node } from './tree'

/** An interface circle's radius: a port in use, on a hub's rim. */
export const IFACE = 7.5

/** A device's icon, and the Internet's, as a circle's radius. */
export const ICON = 19

/** Whether an item is a hub, with what hangs off it fanned round it: the router, a switch, an access point, an inferred switch. */
export const isHub = (node: Pick<Node, 'kind'>) => node.kind !== 'device' && node.kind !== 'phone' && node.kind !== 'internet'

/** How many ports a hub has for a cable: all it lists but an access point's radio. */
export const cablePorts = (node: Node) => node.ports.filter((p) => !p.wifi).length

/** The router's port the internet is on, where it has a WAN. */
export const wanOf = (node: Node) => node.ports.find((p) => p.wan)?.port

/** An item's size on the map: a hub is round (`round`, its radius), with its interfaces on its rim. */
export type Shape = { w: number; h: number; round?: number }

/** How many of a hub's ports have something on them: its children's, the router's internet, and anything else's uplink. */
export function portsInUse(node: Node, root: boolean): number {
  const own = root ? (wanOf(node) !== undefined ? 1 : 0) : 1
  return node.children.filter((a) => a.port !== undefined).length + own
}

export function shapeOf(node: Node, root = node.kind === 'appliance'): Shape {
  if (node.kind === 'inferred_switch') return { w: 28, h: 28 }
  if (!isHub(node)) return { w: 2 * ICON + 2, h: 2 * ICON + 2 }
  // Round, and wide enough that its interfaces space out round the rim.
  const base = node.kind === 'access_point' ? 24 : 28
  const r = Math.max(base, (portsInUse(node, root) * (2 * IFACE + 4) * 1.3) / (2 * Math.PI))
  return { w: 2 * r, h: 2 * r, round: r }
}

/** Orange, needing attention (docs/design/interaction.md, Colour): what an open anomaly is on. */
export const ATTENTION = '#f97316'
/** The Internet's line. */
export const BLUE = '#3b82f6'
/** A Wi-Fi line, from an access point to what is on its Wi-Fi: solid, light blue. */
export const WIFI = '#38bdf8'
/** A cable. */
export const CABLE = '#94a3b8'

/** A line's colour: orange where an open anomaly is (a slow cable too), blue for the Internet's and for a phone the home's internet goes over (#507), light blue on Wi-Fi, grey on a cable. */
export function lineColour(attach: Attach): string {
  if (attach.attention) return ATTENTION
  if (attach.item.kind === 'internet' || attach.item.inUse) return BLUE
  return attach.wifi ? WIFI : CABLE
}

/** How thick a line is drawn, by the speed its cable runs at: 100 Mbit/s thin, 1 Gbit/s, 2.5 Gbit/s, 10 Gbit/s thickest; Wi-Fi thin, an unknown speed plain. */
export function lineWidth(attach: { wifi: boolean; speed?: number }): number {
  if (attach.wifi) return 1.8
  if (!attach.speed) return 2.5
  return attach.speed >= 10000 ? 7 : attach.speed >= 2500 ? 5 : attach.speed >= 1000 ? 3 : 1.4
}
