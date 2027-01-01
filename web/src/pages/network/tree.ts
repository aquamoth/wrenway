// The network map's tree, worked out from what the appliance says (plain logic, no drawing): the
// router at its root, and under each item what hangs off it, by the port it is on.
//
// - **Links** (`links`) hang an item of infrastructure off the item at their nearer end, at that end's
//   port, landing on the far end's port, its uplink. Where the appliance can't tell a port, the cable
//   leaves the parent's body, or lands on the item's, not a port. A link over an access point's Wi-Fi
//   (source `wifi_client`, #174) hangs an extender off it on Wi-Fi, with the signal the access point
//   hears it at, and no port at either end.
// - **Devices** hang off their attachment point: the item, at its port. One on an access point with no
//   port is on its Wi-Fi, with its signal where the access point tells it, unless the appliance can't
//   tell where the device is (`unknown`), and only puts it there; one on the router with no port is on
//   the router's own Wi-Fi (#275). A device on the network in several places at once
//   (`attachment_points`, #256), as a laptop with its cable and its Wi-Fi both up, hangs off the
//   first and has a line from each other place too (`elsewhere`): drawn once.
// - **What the appliance can't place yet** (a switch or an access point the owner trusted that no
//   link reaches, a device with no attachment point, as after the box restarted) hangs off the router
//   with no port, as the core hangs a device no switch learned off the switch nearest the box.
//
// **Anomalies** the owner hasn't accepted mark what they are on, to draw it orange: an item, or a
// port of one, and the cable that leaves that port (to a device too). A slow cable's is marked so as
// well, to show its speed on the wire.
//
// **Phones** on the router's USB (#507) hang off the router with no port, whether the home's internet
// goes over them or not.
//
// The infrastructure drawn is the router, every inferred switch, and every switch and access point the
// router found. One nobody trusted yet (#164), and one in the Black hole (#166), is `apart`, in its
// group. One nobody trusted yet hangs where the router placed it, from what it and its neighbours tell
// (#175), and is greyed (`dim`), as is every switch or access point behind it, which waits for it:
// trust goes outward from the router, one hop at a time. A device behind it keeps its own look: it is
// on the network all the same. One in the Black hole (#180) hangs where the router last placed it, from
// what it told before it went in and the link the router last had to it, greyed with its group's mark,
// and everything behind it greyed too, devices included: it cuts them off, though each keeps its own
// group. Its sheet takes it out again.
//
// What the web UI hides (devices/shown.ts, #166) is left out: a device in Untrusted while it is
// offline, and a switch or an access point nobody trusted while it is offline. The filter (`Filter`,
// online devices only at first) takes out devices, and with an access group a switch or an access
// point apart in it: a trusted one always stays. Hiding the Black hole hides what it cuts off too.
import type { Likely } from '../../devices/icon'
import type { Anomaly, Device, Infrastructure, Schemas, Wan } from '../../api/client'
import { isShown } from '../../devices/shown'
import { down, markOf, onlyPhone, PHONE_ICON, phoneState, unconnected, type Marked, type Phone } from '../../wan/internet'

export type Link = Schemas['Link']
/** What an item is; `internet` is the map's own, on the router's WAN port; `phone` one on the router's USB (#507), which may be a device on its Wi-Fi too. */
export type Kind = Infrastructure['spec']['kind'] | 'device' | 'phone' | 'internet'

/** One item of the map: an item of infrastructure, the router included, or a device. */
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
  /** On the router: its internet port has no internet, so the Internet's line is red, though the home may be online over a phone (#507). */
  internetDown?: boolean
  /** On the router: how its Internet is drawn, once the appliance told of it. With mobile internet alone, the phone it comes over is the Internet's own (`via`), on its USB. Null while the home has no internet connection: there is none to draw. */
  internet?: { connection?: Marked; via?: string; usb?: number } | null
  /** One of the home's internet connections, the Internet itself or a phone that stands in for it: a globe, numbered once there are several (#507). */
  connection?: Marked
  /** On the Internet: the phone it comes over, where the home has no internet cable. */
  via?: string
  /** Whether a phone is in use, waits or doesn't share its internet: what its mark says. */
  state?: string
  /** A device's own icon (`spec.icon`, #223), if it has one. */
  icon?: string | null
  /** What a device likely is and the system it likely runs (its `status`), whose icon is its default. */
  likely?: Likely
  /** A device on its way to its group's subnet, which it hasn't taken its new address in yet (#197). */
  moving?: Schemas['Moving']
  /** A device still at an address another DHCP server handed out, once the router serves its own range again (#321). */
  oldIp?: boolean
  /** Its ports by number, as the appliance lists them, which is the WAN's, which is an access point's radio (`wifi`), and which has an open anomaly. */
  ports: { port: number; wan: boolean; wifi?: boolean; attention?: boolean }[]
  /** A switch or an access point the router doesn't rely on, by its group: one the router found that nobody trusted yet (`untrusted`), or one in the Black hole (`black_hole`). A tap opens its sheet. */
  apart?: 'untrusted' | 'black_hole'
  /** Greyed: a switch or an access point nobody trusted yet, or an item of infrastructure behind one, which waits for it (#175); one in the Black hole, and everything behind it, devices too, which it cuts off (#180). */
  dim?: boolean
  /** A switch or an access point the owner trusted, which waited for Trust since it was reached over Wi-Fi (#203); not one reached by cable. First boot ticks it, where one reached by cable is trusted from the moment it is found. */
  trusted?: boolean
  /** Whether an anomaly the owner hasn't accepted is on it, or, before Activate, it hands out addresses on the LAN (#318). */
  attention?: boolean
  /** What hangs off it: by port, in port order, then what is on no port. */
  children: Attach[]
  /** A device's other places on the network (#256): a line from each, besides the one it hangs off. */
  elsewhere?: Elsewhere[]
  /** How many devices have a line from it besides those that hang off it (#256). */
  alsoHere?: number
}

/** A device's line from another place it is on (#256): `attach` as if it hung off `parent` there. */
export type Elsewhere = {
  parent: Node
  attach: Attach
  /** Whether `parent` is in the Black hole, or behind one: the device is cut off there. */
  cut?: boolean
}

/** How an item hangs off its parent: the cable (or the Wi-Fi) from the parent's port to its own. */
export type Attach = {
  /** Drawn here for layout only. The router cannot confirm this cable. */
  unknown?: boolean
  /** The parent's port it is on; none where the appliance can't tell, or on Wi-Fi. */
  port?: number
  /** Its own port that leads back up to the parent: its uplink. */
  uplink?: number
  /** One of the home's internet connections, which should have internet and has none: drawn red (#507). */
  down?: boolean
  /** On the router's USB, not a port: a phone (#507), by a number no port has. */
  usb?: number
  /** On an access point's Wi-Fi, or the router's own, not a cable. */
  wifi: boolean
  /** The speed the cable runs at, in Mbit/s, where the appliance can tell. */
  speed?: number
  /** Whether an anomaly the owner hasn't accepted is on the parent's port it is on, so on its cable. */
  attention?: boolean
  /** Whether its cable runs slower than both its ends can, an anomaly the owner hasn't accepted: its speed is shown on the wire. */
  slow?: boolean
  /** A device's or an extender's Wi-Fi signal, in dBm, while it is online, where its access point tells. */
  signal?: number
  item: Node
}

/** Which known devices the map draws: those online, or all of them; and the access groups whose devices it hides. */
export type Filter = { show: 'online' | 'all'; hidden: ReadonlySet<string> }

/** What the map draws at first: the devices online, of every group (#171). */
export const ONLINE_ONLY: Filter = { show: 'online', hidden: new Set() }

export const EVERY_DEVICE: Filter = { show: 'all', hidden: new Set() }

/** Whether the filter differs from what the map draws at first: the dot on the funnel. */
export const filtersOn = (filter: Filter): boolean => filter.show !== ONLINE_ONLY.show || filter.hidden.size > 0

/** The key of a device's or an item of infrastructure's node (`Node.key`), by its id. */
export const keyOf = (kind: 'device' | 'item', id: string) => `${kind}:${id}`

/** The router's id as an item of infrastructure (`APPLIANCE` in crates/core/src/wiring.rs). */
export const ROUTER = 'appliance'

/** Whether the map draws a device: one the web UI shows, as the filter says. */
export function shows(filter: Filter, device: Device): boolean {
  if (!isShown(device) || filter.hidden.has(device.spec.group)) return false
  return filter.show === 'all' || device.status.online
}

/** Why a switch or an access point is apart (`Node.apart`): in the Black hole, or nobody trusted it yet. */
export function apartIn(item: Infrastructure): Node['apart'] {
  if (item.spec.black_hole) return 'black_hole'
  return item.spec.trusted === false ? 'untrusted' : undefined
}

/** Whether the map draws an item of infrastructure: one the web UI shows, but one apart in a group the filter hides. */
export function isDrawn(filter: Filter, item: Infrastructure): boolean {
  const apart = apartIn(item)
  return isShown(item) && !(apart && filter.hidden.has(apart))
}

/** An item of infrastructure as the map draws it, with nothing hanging off it yet: its sheet's disc too. Marked by the anomalies the owner hasn't accepted, and while it hands out addresses on the LAN before Activate (#318). */
export function itemNode(item: Infrastructure, anomalies: Anomaly[] = []): Node {
  const open = anomalies.filter((a) => !a.spec.accepted && a.status.on.item === item.id)
  return {
    key: keyOf('item', item.id),
    id: item.id,
    kind: item.spec.kind,
    name: item.spec.name,
    model: item.status.model ?? undefined,
    online: item.status.online,
    apart: apartIn(item),
    trusted: (item.spec.trusted === true && item.status.over_wifi) || undefined,
    ports: item.status.ports.map(({ port, wan, wifi }) => ({ port, wan, wifi, attention: open.some(({ status: { on } }) => on.port === port) })),
    attention: open.some(({ status: { on } }) => on.port == null) || item.status.dhcp_server,
    children: [],
  }
}

/** The map's tree, its root the router; `undefined` while the appliance hasn't listed itself. The phones on the router's USB, and whether its internet is down, are `wan`'s. */
export function tree(infrastructure: Infrastructure[], links: Link[], devices: Device[], filter: Filter, anomalies: Anomaly[] = [], wan?: Wan): Node | undefined {
  const open = anomalies.filter((a) => !a.spec.accepted)
  const onPort = (id: string, port?: number | null, kind?: Anomaly['status']['kind']) =>
    port != null && open.some(({ status }) => status.on.item === id && status.on.port === port && (!kind || status.kind === kind))
  const slow = (id: string, port?: number | null) => onPort(id, port, 'slow_cable')
  const nodes = new Map<string, Node>()
  // One in the Black hole the filter hides is placed all the same, and taken out with its branch below.
  const placedApart = (i: Infrastructure) => isDrawn(filter, i) || (isShown(i) && apartIn(i) === 'black_hole')
  for (const item of infrastructure.filter(placedApart)) nodes.set(item.id, itemNode(item, open))
  const root = nodes.get(ROUTER)
  if (!root) return undefined

  // Links come from the box outwards, so the item at a link's nearer end is placed before it. A link
  // the tree can't take (to something not drawn, to what already hangs somewhere, or off what isn't
  // placed) is left out, and whatever no link placed hangs off the router.
  const placed = new Set([ROUTER])
  // First those no link reaches: the appliance may know what is behind one all the same.
  const far = new Set(links.map(({ status }) => status.ends[1]?.item))
  const unlinked = (node: Node) => {
    root.children.push({ unknown: true, wifi: false, item: node })
    placed.add(node.id)
  }
  for (const node of nodes.values()) if (node.id !== ROUTER && !far.has(node.id)) unlinked(node)
  for (const { status } of links) {
    const [near, far] = status.ends
    const parent = nodes.get(near?.item ?? '')
    const child = nodes.get(far?.item ?? '')
    if (!parent || !child || placed.has(child.id) || !placed.has(parent.id)) continue
    if (status.source === 'wifi_client') parent.children.push({ wifi: true, signal: child.online ? (status.signal_dbm ?? undefined) : undefined, item: child })
    else parent.children.push({ port: near.port ?? undefined, uplink: far.port ?? undefined, wifi: false, speed: status.speed_mbps ?? undefined, attention: onPort(parent.id, near.port), slow: slow(parent.id, near.port), item: child })
    placed.add(child.id)
  }
  for (const node of nodes.values()) if (!placed.has(node.id)) unlinked(node)

  for (const device of devices) {
    if (!shows(filter, device)) continue
    const point = device.status.attachment_point
    const parent = (point && nodes.get(point.item)) || root
    const port = parent === root && point?.item !== ROUTER ? undefined : (point?.port ?? undefined)
    const unplaced = device.status.attachment_points.some(({ at, unknown }) => unknown && at.item === point?.item && at.port === point?.port)
    const wifi = port === undefined && !unplaced && (parent.kind === 'access_point' || point?.item === ROUTER)
    const item: Node = { key: keyOf('device', device.id), id: device.id, kind: 'device', name: device.spec.name, icon: device.spec.icon, likely: device.status, online: device.status.online, group: device.spec.group, moving: device.status.moving ?? undefined, oldIp: device.status.old_ip || undefined, ports: [], children: [] }
    parent.children.push({
      port,
      wifi,
      // The core puts a device nobody learned under the nearest switch or access point.
      // An inferred switch has no numbered ports even when its branch is known.
      unknown: !wifi && port === undefined && parent.kind !== 'inferred_switch',
      speed: device.status.link_speed_mbps ?? undefined,
      slow: slow(parent.id, port),
      signal: wifi ? (device.status.signal_dbm ?? undefined) : undefined,
      // A device that hands out addresses on the LAN before Activate marks its cable (#318).
      attention: onPort(parent.id, port) || device.status.dhcp_server,
      item,
    })
    // Each other place it is on, where its item is drawn.
    for (const { at, link_speed_mbps, signal_dbm, unknown } of device.status.attachment_points) {
      const there = nodes.get(at.item)
      if (!there || (at.item === point?.item && at.port === point?.port)) continue
      const p = at.port ?? undefined
      const onWifi = p === undefined && !unknown && (there.kind === 'access_point' || at.item === ROUTER)
      const attach: Attach = { port: p, wifi: onWifi, unknown: unknown && p === undefined && there.kind !== 'inferred_switch', speed: link_speed_mbps ?? undefined, slow: slow(there.id, p), signal: onWifi ? (signal_dbm ?? undefined) : undefined, attention: onPort(there.id, p), item }
      item.elsewhere = [...(item.elsewhere ?? []), { parent: there, attach }]
      there.alsoHere = (there.alsoHere ?? 0) + 1
    }
  }

  if (wan) {
    root.internetDown = down(wan) || undefined
    const own = onlyPhone(wan)
    root.internet = unconnected(wan) ? null : own ? { connection: markOf(wan, own), via: own.name, usb: usbOf(wan, own) } : { connection: markOf(wan) }
    for (const phone of wan.status.mobile) {
      if (phone === own) continue
      const { text, hint } = phoneState(wan, phone)
      const attention = !!hint || undefined
      const connection = markOf(wan, phone)
      root.children.push({ usb: usbOf(wan, phone), wifi: false, attention, down: connection?.broken || undefined, item: { key: `phone:${phone.id}`, id: phone.id, kind: 'phone', name: phone.name, icon: PHONE_ICON, online: true, connection, state: text, attention, ports: [], children: [] } })
    }
  }
  for (const node of nodes.values()) node.children = ordered(node.children)
  if (filter.hidden.has('black_hole')) pruneHoled(root)
  const cut = new Set<Node>()
  greyFrom(root, false, false, cut)
  for (const node of nodes.values()) for (const { item } of node.children) for (const e of item.elsewhere ?? []) e.cut = cut.has(e.parent) || undefined
  return root
}

/** Which of the router's USB places a phone is on, numbered after any port. */
const usbOf = (wan: Wan, phone: Phone) => 101 + wan.status.mobile.indexOf(phone)

/** Takes out each switch or access point in the Black hole below `node`, with what it cuts off. */
function pruneHoled(node: Node) {
  node.children = node.children.filter(({ item }) => item.apart !== 'black_hole')
  for (const { item } of node.children) pruneHoled(item)
}

/**
 * Greys each switch or access point nobody trusted yet below `node`, and every item of infrastructure
 * behind it (`waiting`), but no device; and each one in the Black hole, and everything behind it,
 * devices too (`cut`), each such item of infrastructure gathered in `cutOff`.
 */
function greyFrom(node: Node, waiting: boolean, cut: boolean, cutOff: Set<Node>) {
  for (const { item } of node.children) {
    if (item.kind === 'phone') continue
    if (item.kind === 'device') {
      item.dim = cut || undefined
      continue
    }
    const holed = cut || item.apart === 'black_hole'
    const waits = waiting || item.apart === 'untrusted'
    item.dim = holed || waits || undefined
    if (holed) cutOff.add(item)
    greyFrom(item, waits, holed, cutOff)
  }
}

/** Port order, then what is on no port: infrastructure first, each in the order it came. */
function ordered(children: Attach[]): Attach[] {
  const rank = (a: Attach) => (a.port !== undefined ? 0 : a.item.kind === 'device' ? 2 : a.item.kind === 'phone' ? 3 : 1)
  return children
    .map((a, i) => ({ a, i }))
    .sort((x, y) => rank(x.a) - rank(y.a) || (x.a.port ?? 0) - (y.a.port ?? 0) || x.i - y.i)
    .map(({ a }) => a)
}
