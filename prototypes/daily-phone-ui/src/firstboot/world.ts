// PROTOTYPE — the simulated world behind first boot: two hardware situations, and the daily-UI state a fresh
// install lands in. Mock data only. Names and addresses are made up.
import { initialNow, type Device, type DeviceType, type Group, type Link, type NetNode } from '../mock'
import type { State } from '../store'

export type Hw = 'plain' | 'complete'
export type Via = 'wifi' | 'cable'

export const SETUP_IP = '10.0.0.1'
export const SETUP_SSID = 'Router setup'

/** A unit the appliance can see on the wire before setup. Unmanaged switches and stock access points never show up. */
export interface Found {
  id: string
  name: string
  kind: 'switch' | 'ap'
  adoptable: boolean // on the supported list, so the appliance configures it
  parent: string
  ports?: number
}

export interface Scenario {
  hw: Hw
  title: string
  blurb: string
  ports: number // the appliance's own Ethernet ports
  found: Found[]
  wifiFromAps: { ssid: string; pass: string } | null // read back from adopted access points
  household: [string, DeviceType][] // devices already on the network when the appliance goes in
}

export const SCENARIOS: Record<Hw, Scenario> = {
  plain: {
    hw: 'plain',
    title: 'Plain: two-port box',
    blurb: 'Two-port box, an unmanaged switch, two access points on stock firmware.',
    ports: 2,
    found: [],
    wifiFromAps: null,
    household: [
      ['iPhone', 'phone'], ['Galaxy-S24', 'phone'], ['iPad', 'tablet'], ['Pixel-Tablet', 'tablet'], ['LG-webOS-TV', 'tv'],
      ['Nintendo Switch', 'console'], ['DESKTOP-7Q2K', 'desktop'], ['Echo-Dot', 'speaker'], ['HP-Printer', 'printer'],
      ['ESP_3C2A11', 'iot'], ['Watch', 'watch'], ['MacBook-Pro', 'laptop'], ['android-7f3a', 'unknown'],
    ],
  },
  complete: {
    hw: 'complete',
    title: 'Complete: managed switches and APs',
    blurb: 'Central box with Wi-Fi off, a managed PoE switch, three VLAN-capable APs, a second managed switch and an unmanaged one.',
    ports: 2,
    found: [
      { id: 'sw1', name: 'PoE switch', kind: 'switch', adoptable: true, parent: 'router', ports: 8 },
      { id: 'ap1', name: 'Access point', kind: 'ap', adoptable: true, parent: 'sw1' },
      { id: 'ap2', name: 'Access point', kind: 'ap', adoptable: true, parent: 'sw1' },
      { id: 'ap3', name: 'Access point', kind: 'ap', adoptable: true, parent: 'sw2' },
      { id: 'sw2', name: 'Switch', kind: 'switch', adoptable: false, parent: 'sw1', ports: 5 },
    ],
    wifiFromAps: { ssid: 'Example-Home', pass: 'maple-river-copper-42' },
    household: [
      ['iPhone', 'phone'], ['iPhone-2', 'phone'], ['Galaxy-S24', 'phone'], ['Pixel-8', 'phone'], ['iPad', 'tablet'], ['iPad-2', 'tablet'],
      ['Nintendo Switch', 'console'], ['Gaming-PC', 'desktop'], ['MacBook-Air', 'laptop'], ['LG-webOS-TV', 'tv'], ['Echo-Dot', 'speaker'],
      ['Thermostat', 'iot'], ['Robot vacuum', 'iot'], ['Doorbell', 'iot'], ['HP-Printer', 'printer'], ['Watch', 'watch'],
      ['ESP_3C2A11', 'iot'], ['android-7f3a', 'unknown'],
    ],
  },
}

/** "Access point 2": numbered within its kind, so names stay stable as units show up. */
export function unitName(sc: Scenario, f: Found) {
  if (!f.adoptable) return f.name
  return `${f.name} ${sc.found.filter((x) => x.kind === f.kind && x.adoptable).indexOf(f) + 1}`
}

/** Suggested passwords: four short words and a number, easy to read aloud and to type once. */
const WORDS = ['otter', 'maple', 'canyon', 'ember', 'harbor', 'violet', 'quartz', 'meadow', 'falcon', 'cobalt', 'juniper', 'lantern', 'pepper', 'summit', 'willow', 'saffron']
export function suggestPassword() {
  const pick = () => WORDS[Math.floor(Math.random() * WORDS.length)]
  return `${pick()}-${pick()}-${pick()}-${10 + Math.floor(Math.random() * 90)}`
}

const zeros = () => [0, 0, 0, 0, 0, 0, 0]
const mac = (n: number) => `02:00:5e:10:${(n >> 8).toString(16).padStart(2, '0')}:${(n & 255).toString(16).padStart(2, '0')}`

/** The daily UI's state right after setup: one trusted group with the device that set it up, everything else Untrusted. */
export function freshInstall(sc: Scenario, via: Via, opts: { online: boolean; adopted: string[] }): State {
  const now = initialNow()
  const groups: Group[] = [
    { id: 'trusted', name: 'Trusted', kind: 'normal', paused: false, filtering: 'Off', icon: '🔑', color: 'bg-sky-500', timeOnline: zeros() },
    { id: 'visitors', name: 'Visitors', kind: 'visitors', paused: false, filtering: 'Off', icon: '🧳', color: 'bg-pink-400', timeOnline: zeros() },
    { id: 'untrusted', name: 'Untrusted', kind: 'untrusted', paused: false, filtering: 'Throttled, isolated, lookups logged', icon: '❔', color: 'bg-slate-400', timeOnline: zeros() },
    { id: 'blackhole', name: 'Black hole', kind: 'blackhole', paused: false, filtering: 'All traffic dropped silently', icon: '🕳️', color: 'bg-slate-900', timeOnline: zeros() },
  ]
  const aps = sc.found.filter((f) => f.kind === 'ap').map((f) => f.id)
  const edge = (i: number) => (aps.length ? aps[i % aps.length] : 'router')
  const me: Device = {
    id: 'me', name: via === 'wifi' ? 'Your phone' : 'Your laptop', type: via === 'wifi' ? 'phone' : 'laptop', groupId: 'trusted', rate: 0.4,
    nodeId: via === 'wifi' ? 'router' : sc.found[0]?.id ?? 'router', band: via === 'wifi' ? '5 GHz' : 'Wired', signal: via === 'wifi' ? 'Great' : 'Wired',
    mac: mac(1), usage: zeros(), thisDevice: true,
  }
  const devices: Device[] = [me, ...sc.household.map(([name, type], i): Device => ({
    id: `h${i}`, name, type, groupId: 'untrusted', rate: opts.online ? Math.round(Math.random() * 20) / 10 : 0, nodeId: edge(i),
    band: '5 GHz', signal: 'Good', mac: mac(100 + i), usage: zeros(), untrustedSince: now - Math.floor(Math.random() * 4) * 60_000,
    lookups: ['time.example.org', 'push.example.com'],
  }))]
  const nodes: NetNode[] = [
    { id: 'internet', name: 'Internet', kind: 'internet', online: opts.online, location: 'Your provider', offlineSince: opts.online ? undefined : now },
    { id: 'router', name: 'Router', kind: 'router', parent: 'internet', online: true, location: '', port: 1, ports: sc.ports, speed: '1 Gbps' },
    ...sc.found.map((f, i): NetNode => ({ id: f.id, name: unitName(sc, f), kind: f.kind, parent: f.parent, online: true, location: '', port: i + 2, ports: f.ports, speed: '1 Gbps' })),
  ]
  const links: Link[] = [
    { id: 'l-wan', from: 'internet', to: 'router', medium: 'Internet', expectedDown: 500, expectedUp: 100 },
    ...sc.found.map((f): Link => ({ id: `l-${f.id}`, from: f.parent, to: f.id, medium: 'Ethernet', expectedDown: 1000 })),
  ]
  return { now, role: 'owner', overrides: [], testing: [], groups, devices, schedules: [], nodes, links, usage24h: Array(96).fill(0), toast: undefined }
}
