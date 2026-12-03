// PROTOTYPE (#140), throwaway: mock wiring for the Network tab's wiring scheme. Nothing here talks to
// the appliance. Names and models are made up.

export type Group = { id: string; name: string; icon: string; color: string }

export const GROUPS: Record<string, Group> = {
  home: { id: 'home', name: 'Home', icon: '🏠', color: '#2563eb' },
  kids: { id: 'kids', name: 'Kids', icon: '🧒', color: '#16a34a' },
  iot: { id: 'iot', name: 'Gadgets', icon: '💡', color: '#9333ea' },
  visitors: { id: 'visitors', name: 'Visitors', icon: '👋', color: '#0891b2' },
  untrusted: { id: 'untrusted', name: 'Untrusted', icon: '❔', color: '#64748b' },
}

/** A model the appliance knows the look of; anything else is drawn plainly. */
export type Model = 'wrenway-box' | 'example-gs16' | 'example-gs8' | 'example-ap-puck' | 'generic'

export type Anomaly = { why: string; fix?: string }

export type Kind = 'router' | 'switch' | 'ap' | 'inferred' | 'device'

export type Item = {
  id: string
  kind: Kind
  name: string
  model?: Model
  modelName?: string
  /** Switches and the router: how many ports. */
  ports?: number
  /** The router: which port is the WAN. */
  wan?: number
  /** Devices: their access group. */
  group?: string
  /** Devices: online now, or offline (known, but not on the network now). */
  online?: boolean
  icon?: string
  reported?: boolean
  anomaly?: Anomaly
  /** What hangs off this item, by its port. */
  children: Attach[]
}

export type Attach = {
  /** The parent's port it is cabled to (none for Wi-Fi). */
  port?: number
  /** The child's own port that leads back up. */
  uplink?: number
  /** A link the appliance worked out but the owner hasn't confirmed. */
  unconfirmed?: boolean
  /** How the appliance knows it. */
  source?: string
  wifi?: boolean
  /** A cable: the speed it runs at, and what both its ends could do, in Mbit/s. */
  speed?: number
  expected?: number
  /** Wi-Fi: the signal, in dBm, while the device is online. */
  signal?: number
  anomaly?: Anomaly
  item: Item
}

const device = (id: string, name: string, icon: string, group: string, online = true): Item => ({ id, kind: 'device', name, icon, group, online, children: [] })
const cable = (port: number, item: Item, extra: Partial<Attach> = {}): Attach => ({ port, uplink: item.kind === 'device' ? undefined : 1, item, source: 'LLDP', ...extra })
const wifi = (item: Item, signal?: number): Attach => ({ wifi: true, signal: item.online === false ? undefined : signal, item })

export const ROUTER: Item = {
  id: 'router',
  kind: 'router',
  name: 'Router',
  model: 'wrenway-box',
  modelName: 'Two-port box',
  ports: 4,
  wan: 1,
  children: [
    cable(
      2,
      {
        id: 'office',
        kind: 'switch',
        name: 'Office switch',
        model: 'example-gs16',
        modelName: 'Example GS-16',
        ports: 16,
        reported: true,
        children: [
          cable(
            2,
            {
              id: 'hall',
              kind: 'switch',
              name: 'Hall switch',
              model: 'example-gs8',
              modelName: 'Example GS-8',
              ports: 8,
              reported: true,
              anomaly: { why: "This switch can't put devices on their group's VLAN, so its devices are kept apart by address only.", fix: 'Plug devices that need strong separation into the Office switch instead.' },
              children: [
                cable(3, device('console', 'Game console', '🎮', 'kids', false), { speed: 1000 }),
                cable(5, device('kidspc', 'Desk PC', '🖥️', 'kids'), { speed: 1000 }),
                cable(8, {
                  id: 'ap2',
                  kind: 'ap',
                  name: 'Upstairs AP',
                  model: 'generic',
                  modelName: 'Unknown model',
                  reported: true,
                  children: [wifi(device('tablet', 'Tablet', '📱', 'kids'), -55), wifi(device('phone3', 'Phone', '📱', 'kids', false))],
                }, { speed: 1000 }),
              ],
            },
            { source: 'forwarding table', unconfirmed: true, speed: 1000 },
          ),
          cable(3, {
            id: 'ap1',
            kind: 'ap',
            name: 'Living room AP',
            model: 'example-ap-puck',
            modelName: 'Example AP',
            reported: true,
            children: [
              wifi(device('phone1', 'Phone', '📱', 'home'), -48),
              wifi(device('phone2', 'Phone', '📱', 'home'), -63),
              wifi(device('speaker', 'Speaker', '🔊', 'iot'), -74),
              wifi(device('guest', 'Guest phone', '📱', 'visitors'), -82),
            ],
          }, { speed: 2500 }),
          cable(
            5,
            {
              id: 'desk',
              kind: 'inferred',
              name: '3 devices',
              children: [
                { item: device('ws', 'Workstation', '💻', 'home') },
                { item: device('vm1', 'Build VM', '🧪', 'home') },
                { item: device('vm2', 'Test VM', '🧪', 'untrusted', false) },
              ],
            },
            { source: 'several addresses, no LLDP', speed: 1000, anomaly: { why: 'Several devices share port 5, so they are kept apart by address only.', fix: 'Give each its own port on the Office switch.' } },
          ),
          cable(7, device('tv', 'TV', '📺', 'iot'), { speed: 100 }),
          cable(9, device('nas', 'Storage', '🗄️', 'home'), { speed: 100, expected: 1000, anomaly: { why: 'Port 9 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.', fix: 'Try another cable, or another port.' } }),
          cable(12, device('printer', 'Printer', '🖨️', 'iot', false), { speed: 100 }),
        ],
      },
      { uplink: 1, speed: 2500 },
    ),
    cable(3, device('laptop', 'Laptop', '💻', 'home'), { speed: 1000 }),
    // A Windows laptop on a cable, with two Linux VMs bridged onto it (Hyper-V's external switch, or
    // bridged mode): three hardware addresses behind port 4 and no LLDP, so an inferred switch.
    cable(
      4,
      {
        id: 'winhost',
        kind: 'inferred',
        name: '3 devices',
        children: [
          { item: device('win', 'Windows laptop', '💻', 'home') },
          { item: device('vmA', 'Linux VM', '🐧', 'home') },
          { item: device('vmB', 'Linux VM', '🐧', 'untrusted') },
        ],
      },
      { source: 'several addresses, no LLDP', speed: 1000 },
    ),
  ],
}

/** Every item with its parent, so a variant can walk up as well as down. */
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

/** How many devices are under an item, all the way down. */
export function deviceCount(item: Item): number {
  return item.children.reduce((n, a) => n + (a.item.kind === 'device' ? 1 : deviceCount(a.item)), 0)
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
