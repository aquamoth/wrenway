// PROTOTYPE (#161), throwaway: mock networks for the star-of-hubs map. Nothing here talks to the
// appliance. Names, models and addresses are made up. Grown from prototype/network-wiring's data.ts,
// rewired so the internet is on the router's port 2 of 4.

export type Group = { id: string; name: string; icon: string; bg: string; fg: string }

export const GROUPS: Record<string, Group> = {
  home: { id: 'home', name: 'Home', icon: '🏠', bg: '#d1fae5', fg: '#065f46' },
  kids: { id: 'kids', name: 'Kids', icon: '🧒', bg: '#ede9fe', fg: '#5b21b6' },
  iot: { id: 'iot', name: 'Gadgets', icon: '💡', bg: '#fce7f3', fg: '#9d174d' },
  visitors: { id: 'visitors', name: 'Visitors', icon: '🧳', bg: '#dbeafe', fg: '#1e40af' },
  untrusted: { id: 'untrusted', name: 'Untrusted', icon: '❔', bg: '#fef3c7', fg: '#78350f' },
}

/** A model the appliance knows the look of; anything else is drawn plainly. */
export type Model = 'wrenway-box' | 'example-gs16' | 'example-gs8' | 'example-ap-puck' | 'generic'

export type Anomaly = { why: string; fix?: string }

export type Kind = 'router' | 'switch' | 'ap' | 'inferred' | 'device' | 'internet'

export type Item = {
  id: string
  kind: Kind
  name: string
  model?: Model
  modelName?: string
  /** Switches and the router: how many ports. */
  ports?: number
  /** The router: the port the internet is on. */
  wan?: number
  /** The router: it has a Wi-Fi radio of its own (this one has none). An access point always has. */
  radio?: boolean
  /** Devices: their access group. */
  group?: string
  /** Devices: online now, or offline (known, but not on the network now). */
  online?: boolean
  icon?: string
  anomaly?: Anomaly
  /** What hangs off this item. */
  children: Attach[]
}

export type Attach = {
  /** The parent's port it is cabled to (none for Wi-Fi, or behind an inferred switch). */
  port?: number
  /** The child's own port that leads back up. */
  uplink?: number
  wifi?: boolean
  /** A cable: the speed it runs at, and what both its ends could do, in Mbit/s. */
  speed?: number
  expected?: number
  /** Wi-Fi: the signal, in dBm, while the device is online. */
  signal?: number
  anomaly?: Anomaly
  item: Item
}

export const isHub = (item: Item) => item.kind !== 'device' && item.kind !== 'internet'

const device = (id: string, name: string, icon: string, group: string, online = true): Item => ({ id, kind: 'device', name, icon, group, online, children: [] })
const cable = (port: number, item: Item, extra: Partial<Attach> = {}): Attach => ({ port, item, ...extra })
const wifi = (item: Item, signal?: number): Attach => ({ wifi: true, signal: item.online === false ? undefined : signal, item })
const behind = (item: Item): Attach => ({ item })

const livingRoomAp = (children: Attach[]): Item => ({
  id: 'ap1',
  kind: 'ap',
  name: 'Living room AP',
  model: 'example-ap-puck',
  modelName: 'Example AP',
  children,
})

const hallwayExtender = (children: Attach[]): Item => ({
  id: 'ext',
  kind: 'ap',
  name: 'Hallway extender',
  model: 'generic',
  modelName: 'Example extender',
  children,
})

const officeSwitch =(children: Attach[]): Item => ({
  id: 'office',
  kind: 'switch',
  name: 'Office switch',
  model: 'example-gs16',
  modelName: 'Example GS-16',
  ports: 16,
  children,
})

const router = (children: Attach[]): Item => ({
  id: 'router',
  kind: 'router',
  name: 'Router',
  model: 'wrenway-box',
  modelName: 'Four-port box',
  ports: 4,
  wan: 2,
  children,
})

/** The whole network, as the Network tab shows it once everything is set up. */
export const NETWORK: Item = router([
  // A Windows laptop on a cable, with two Linux VMs bridged onto it: three hardware addresses behind
  // port 1 and no LLDP, so an inferred switch.
  cable(
    1,
    {
      id: 'winhost',
      kind: 'inferred',
      name: '3 devices',
      children: [behind(device('win', 'Windows laptop', '💻', 'home')), behind(device('vmA', 'Linux VM', '🐧', 'home')), behind(device('vmB', 'Linux VM', '🐧', 'untrusted'))],
    },
    { speed: 1000 },
  ),
  cable(3, device('laptop', 'Laptop', '💻', 'home'), { speed: 1000 }),
  cable(
    4,
    officeSwitch([
      cable(
        1,
        livingRoomAp([
          wifi(device('phone1', 'Phone', '📱', 'home'), -48),
          wifi(device('phone2', 'Phone', '📱', 'home'), -63),
          wifi(device('speaker', 'Speaker', '🔊', 'iot'), -74),
          wifi(device('guest', 'Guest phone', '📱', 'visitors'), -82),
          wifi(device('watch', 'Watch', '⌚', 'home', false)),
          // A Wi-Fi extender: an access point whose uplink is Living room AP's Wi-Fi, no cable.
          wifi(hallwayExtender([wifi(device('ereader', 'E-reader', '📖', 'home'), -58), wifi(device('doorbell', 'Doorbell camera', '🔔', 'iot'), -81), wifi(device('guest2', 'Guest laptop', '💻', 'visitors'), -66)]), -67),
        ]),
        { uplink: 1, speed: 2500 },
      ),
      cable(
        2,
        {
          id: 'hall',
          kind: 'switch',
          name: 'Hall switch',
          model: 'example-gs8',
          modelName: 'Example GS-8',
          ports: 8,
          anomaly: { why: "This switch can't put devices on their group's VLAN, so its devices are kept apart by address only.", fix: 'Plug devices that need strong separation into the Office switch instead.' },
          children: [
            cable(3, device('console', 'Game console', '🎮', 'kids', false), { speed: 1000 }),
            cable(5, device('kidspc', 'Desk PC', '🖥️', 'kids'), { speed: 1000 }),
            cable(
              8,
              {
                id: 'ap2',
                kind: 'ap',
                name: 'Upstairs AP',
                model: 'generic',
                modelName: 'Unknown model',
                children: [wifi(device('tablet', 'Tablet', '📱', 'kids'), -55), wifi(device('phone3', 'Phone', '📱', 'kids', false))],
              },
              { uplink: 1, speed: 1000 },
            ),
          ],
        },
        { uplink: 1, speed: 1000 },
      ),
      cable(
        5,
        {
          id: 'desk',
          kind: 'inferred',
          name: '3 devices',
          children: [behind(device('ws', 'Workstation', '🖥️', 'home')), behind(device('vm1', 'Build VM', '🧪', 'home')), behind(device('vm2', 'Test VM', '🧪', 'untrusted', false))],
        },
        { speed: 1000, anomaly: { why: 'Several devices share port 5, so they are kept apart by address only.', fix: 'Give each its own port on the Office switch.' } },
      ),
      cable(7, device('tv', 'TV', '📺', 'iot'), { speed: 100 }),
      cable(9, device('nas', 'Storage', '🗄️', 'home'), { speed: 100, expected: 1000, anomaly: { why: 'Port 9 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.', fix: 'Try another cable, or another port.' } }),
      cable(12, device('printer', 'Printer', '🖨️', 'iot', false), { speed: 100 }),
    ]),
    { uplink: 16, speed: 2500 },
  ),
])

/**
 * What first boot hears, as it hears it (there is no scan, #168): a switch on the router's port 4 at
 * once, then an access point on the switch's port 1, then an extender on that access point's Wi-Fi,
 * then another switch on the switch's port 2.
 */
export const FIRST_BOOT: Item = router([
  cable(
    4,
    officeSwitch([
      cable(1, livingRoomAp([wifi(hallwayExtender([]), -67)]), { uplink: 1, speed: 2500 }),
      cable(2, { id: 'hall', kind: 'switch', name: 'Hall switch', model: 'example-gs8', modelName: 'Example GS-8', ports: 8, children: [] }, { uplink: 1, speed: 1000 }),
    ]),
    { uplink: 16, speed: 2500 },
  ),
])

/** When each item is first heard, in milliseconds after the view opens; anything else at once. */
export const HEARD_AFTER: Record<string, number> = { ap1: 3000, ext: 4500, hall: 6500 }

/** The tree with only the items heard so far. */
export function heardSoFar(item: Item, heard: ReadonlySet<string>): Item {
  return { ...item, children: item.children.filter((a) => heard.has(a.item.id)).map((a) => ({ ...a, item: heardSoFar(a.item, heard) })) }
}

/** Every item with its parent, so the map can walk up as well as down. */
export function index(root: Item) {
  const parent = new Map<string, { item: Item; attach: Attach }>()
  const all = new Map<string, Item>()
  const walk = (item: Item) => {
    all.set(item.id, item)
    for (const a of item.children) {
      parent.set(a.item.id, { item, attach: a })
      walk(a.item)
    }
  }
  walk(root)
  return { parent, all }
}

export type Filter = { show: 'all' | 'online' | 'offline'; hidden: Set<string> }

/** The tree with only the devices the filter shows; switches, access points and inferred switches stay. */
export function filtered(item: Item, f: Filter): Item {
  const keep = (d: Item) => !f.hidden.has(d.group ?? 'untrusted') && (f.show === 'all' || (f.show === 'online') === (d.online !== false))
  return {
    ...item,
    children: item.children.filter((a) => a.item.kind !== 'device' || keep(a.item)).map((a) => (a.item.kind === 'device' ? a : { ...a, item: filtered(a.item, f) })),
  }
}

/** The steps to set a switch or access point up by hand, worked out from its links, as the router's plan has them. */
export function portSteps(item: Item, attach: Attach): string[] {
  const uplink = attach.uplink
  const trunks = [...item.children.filter((a) => a.port !== undefined && isHub(a.item)).map((a) => a.port!), ...(uplink ? [uplink] : [])].sort((a, b) => a - b)
  const lines: string[] = []
  const vlans = 'the LAN untagged (VLAN 1), VLANs 10, 20, 30 and 40 tagged'
  if (item.kind === 'ap') {
    // An extender has no cable: its uplink is the Wi-Fi of the access point it joins.
    if (attach.wifi) lines.push(`Extender mode: join the network's Wi-Fi as its uplink, with ${vlans} carried over it.`)
    else lines.push(`Port ${uplink ?? 1}: trunk, ${vlans}.`)
    lines.push('Wi-Fi: a VLAN per client from RADIUS, by MAC authentication against the router.')
    return lines
  }
  const rest = Array.from({ length: item.ports ?? 0 }, (_, i) => i + 1).filter((p) => !trunks.includes(p))
  lines.push(`${trunks.length === 1 ? 'Port' : 'Ports'} ${listed(trunks)}: trunk, ${vlans}.`)
  if (rest.length) lines.push(`${rest.length === 1 ? 'Port' : 'Ports'} ${ranged(rest)}: MAC authentication (MAB) against the router.`)
  return lines
}

function listed(numbers: number[]): string {
  if (numbers.length < 2) return numbers.join('')
  return `${numbers.slice(0, -1).join(', ')} and ${numbers[numbers.length - 1]}`
}

/** Consecutive numbers as a range: "2 to 15". */
function ranged(numbers: number[]): string {
  const runs: string[] = []
  for (let i = 0; i < numbers.length; ) {
    let j = i
    while (j + 1 < numbers.length && numbers[j + 1] === numbers[j] + 1) j++
    runs.push(j > i + 1 ? `${numbers[i]} to ${numbers[j]}` : j === i + 1 ? `${numbers[i]}, ${numbers[j]}` : `${numbers[i]}`)
    i = j + 1
  }
  return runs.length < 2 ? runs.join('') : `${runs.slice(0, -1).join(', ')} and ${runs[runs.length - 1]}`
}
