// The wiring scheme's tree, worked out from what the appliance says (plain logic, no drawing): the
// router at its root, and under each item what hangs off it, by the port it is on.
//
// - **Links** (`links`) hang an item of infrastructure off the item at their nearer end, at that end's
//   port, landing on the far end's port, its uplink. A link nobody confirmed is marked so, to draw it
//   dashed.
// - **Devices** hang off their attachment point: the item, at its port. One on an access point with no
//   port is on its Wi-Fi, with its signal where the access point tells it.
// - **What the appliance can't place yet** (a switch or an access point the owner trusted that no
//   link reaches, a device with no attachment point, as after the box restarted) hangs off the router
//   with no port, as the core hangs a device no switch learned off the switch nearest the box.
//
// **Anomalies** the owner hasn't accepted mark what they are on, to draw it orange: an item, or a
// port of one, and the cable that leaves that port (to a device too). A slow cable's is marked so as
// well, to show its speed on the wire.
//
// The infrastructure drawn is the router, every inferred switch, and every switch and access point the
// owner trusted, but one in the Black hole: today's Network tab's list. The filter only ever takes out
// devices (`Filter`): infrastructure always stays.
import type { Anomaly, Device, Infrastructure, Schemas } from '../../api/client'

export type Link = Schemas['Link']
export type Kind = Infrastructure['spec']['kind'] | 'device'

/** One item of the scheme: an item of infrastructure, the router included, or a device. */
export type Node = {
  /** Unique in the tree: a device and an item of infrastructure may share an id. */
  key: string
  /** Its id, as the appliance has it (a device's or an item of infrastructure's). */
  id: string
  kind: Kind
  name: string
  /** Its make and model, as it describes itself: how a known one is drawn. */
  model?: string
  /** Whether it is on the network now; for infrastructure, its reachability. */
  online: boolean
  /** A device's access group, by id. */
  group?: string
  /** A panel's ports by number, as the appliance lists them, which is the WAN's, and which has an open anomaly. */
  ports: { port: number; wan: boolean; attention?: boolean }[]
  /** Whether an anomaly the owner hasn't accepted is on it. */
  attention?: boolean
  /** What hangs off it: by port, in port order, then what is on no port. */
  children: Attach[]
}

/** How an item hangs off its parent: the cable (or the Wi-Fi) from the parent's port to its own. */
export type Attach = {
  /** The parent's port it is on; none where the appliance can't tell, or on Wi-Fi. */
  port?: number
  /** Its own port that leads back up to the parent: its uplink. */
  uplink?: number
  /** On an access point's Wi-Fi, not a cable. */
  wifi: boolean
  /** The speed the cable runs at, in Mbit/s, where the appliance can tell. */
  speed?: number
  /** A link the appliance worked out that nobody confirmed (never a device's cable, which is no link). */
  unconfirmed?: boolean
  /** Whether an anomaly the owner hasn't accepted is on the parent's port it is on, so on its cable. */
  attention?: boolean
  /** Whether its cable runs slower than both its ends can, an anomaly the owner hasn't accepted: its speed is shown on the wire. */
  slow?: boolean
  /** A device's Wi-Fi signal, in dBm, while it is online, where its access point tells. */
  signal?: number
  item: Node
}

/** Which known devices the scheme draws: all, only those online, or only those offline; and the access groups whose devices it hides. */
export type Filter = { show: 'all' | 'online' | 'offline'; hidden: ReadonlySet<string> }

export const EVERY_DEVICE: Filter = { show: 'all', hidden: new Set() }

/** The router's id as an item of infrastructure (`APPLIANCE` in crates/core/src/wiring.rs). */
export const ROUTER = 'appliance'

/** Whether the scheme draws a device, as the filter says. */
export function shows(filter: Filter, device: Device): boolean {
  if (filter.hidden.has(device.spec.group)) return false
  if (filter.show === 'online') return device.status.online
  if (filter.show === 'offline') return !device.status.online
  return true
}

/** Whether an item of infrastructure is in the scheme: the router, an inferred switch, or one the owner trusted that isn't in the Black hole. */
export function isDrawn(item: Infrastructure): boolean {
  const { kind, trusted, group } = item.spec
  if (kind === 'appliance' || kind === 'inferred_switch') return true
  return !!trusted && group !== 'black_hole'
}

/** The scheme's tree, its root the router; `undefined` while the appliance hasn't listed itself. */
export function scheme(infrastructure: Infrastructure[], links: Link[], devices: Device[], filter: Filter, anomalies: Anomaly[] = []): Node | undefined {
  const open = anomalies.filter((a) => !a.spec.accepted)
  const onItem = (id: string) => open.some(({ status: { on } }) => on.item === id && on.port == null)
  const onPort = (id: string, port?: number | null, kind?: Anomaly['status']['kind']) =>
    port != null && open.some(({ status }) => status.on.item === id && status.on.port === port && (!kind || status.kind === kind))
  const slow = (id: string, port?: number | null) => onPort(id, port, 'slow_cable')
  const nodes = new Map<string, Node>()
  for (const item of infrastructure.filter(isDrawn)) {
    nodes.set(item.id, {
      key: `item:${item.id}`,
      id: item.id,
      kind: item.spec.kind,
      name: item.spec.name,
      model: item.status.model ?? undefined,
      online: item.status.online,
      ports: item.status.ports.map(({ port, wan }) => ({ port, wan, attention: onPort(item.id, port) })),
      attention: onItem(item.id),
      children: [],
    })
  }
  const root = nodes.get(ROUTER)
  if (!root) return undefined

  // Links come from the box outwards, but one set by hand comes last, and may lead to an item whose
  // own link is set by hand after it: each pass places what hangs off what is placed, until one
  // places nothing. Whatever no pass placed (as links set by hand that make a loop) hangs off the
  // router.
  const placed = new Set([ROUTER])
  for (let more = true; more; ) {
    more = false
    for (const { spec, status } of links) {
      const [near, far] = status.ends
      const parent = nodes.get(near?.item ?? '')
      const child = nodes.get(far?.item ?? '')
      // A link the tree can't take yet, or at all: to something not drawn, to what already hangs
      // somewhere, or off what isn't placed.
      if (!parent || !child || placed.has(child.id) || !placed.has(parent.id)) continue
      parent.children.push({ port: near.port ?? undefined, uplink: far.port ?? undefined, wifi: false, speed: status.speed_mbps ?? undefined, unconfirmed: !spec.confirmed, attention: onPort(parent.id, near.port), slow: slow(parent.id, near.port), item: child })
      placed.add(child.id)
      more = true
    }
  }
  for (const node of nodes.values()) if (!placed.has(node.id)) root.children.push({ wifi: false, item: node })

  for (const device of devices) {
    if (!shows(filter, device)) continue
    const point = device.status.attachment_point
    const parent = (point && nodes.get(point.item)) || root
    const port = parent === root && point?.item !== ROUTER ? undefined : (point?.port ?? undefined)
    const wifi = parent.kind === 'access_point' && port === undefined
    parent.children.push({
      port,
      wifi,
      speed: device.status.link_speed_mbps ?? undefined,
      attention: onPort(parent.id, port),
      slow: slow(parent.id, port),
      signal: wifi ? (device.status.signal_dbm ?? undefined) : undefined,
      item: { key: `device:${device.id}`, id: device.id, kind: 'device', name: device.spec.name, online: device.status.online, group: device.spec.group, ports: [], children: [] },
    })
  }

  for (const node of nodes.values()) node.children = ordered(node.children)
  return root
}

/** Port order, then what is on no port: infrastructure first, each in the order it came. */
function ordered(children: Attach[]): Attach[] {
  const rank = (a: Attach) => (a.port !== undefined ? 0 : a.item.kind === 'device' ? 2 : 1)
  return children
    .map((a, i) => ({ a, i }))
    .sort((x, y) => rank(x.a) - rank(y.a) || (x.a.port ?? 0) - (y.a.port ?? 0) || x.i - y.i)
    .map(({ a }) => a)
}

/** Every item of the tree by key, with what it hangs off: its parent and how. */
export function index(root: Node): Map<string, { node: Node; up?: { parent: Node; attach: Attach } }> {
  const all = new Map<string, { node: Node; up?: { parent: Node; attach: Attach } }>([[root.key, { node: root }]])
  const walk = (parent: Node) => {
    for (const attach of parent.children) {
      all.set(attach.item.key, { node: attach.item, up: { parent, attach } })
      walk(attach.item)
    }
  }
  walk(root)
  return all
}

/** The way from the router down to an item, both included. */
export function pathTo(all: ReturnType<typeof index>, key: string): Node[] {
  const path: Node[] = []
  for (let at = all.get(key); at; at = at.up && all.get(at.up.parent.key)) path.unshift(at.node)
  return path
}
