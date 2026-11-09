// PROTOTYPE — mock data and a tiny schedule engine. No backend; everything lives in memory.

export type GroupKind = 'normal' | 'untrusted' | 'visitors' | 'blackhole'
export interface Group {
  id: string
  name: string
  kind: GroupKind
  paused: boolean
  pausedAt?: number
  filtering: string
  color: string // tailwind bg class
  icon: string // emoji, or a photo as a data URL
  timeOnline: number[] // hours per day, last 7 days, today last
}

export type DeviceType = 'phone' | 'tablet' | 'laptop' | 'desktop' | 'tv' | 'console' | 'speaker' | 'iot' | 'printer' | 'watch' | 'unknown'
export interface Device {
  id: string
  name: string
  type: DeviceType
  groupId: string
  rate: number // Mbps down, right now
  nodeId: string // AP or switch it hangs off
  band: '2.4 GHz' | '5 GHz' | '6 GHz' | 'Wired'
  signal: 'Great' | 'Good' | 'Weak' | 'Wired'
  mac: string
  usage: number[] // GB per day, last 7 days
  port?: number // switch port, for wired devices
  icon?: string // owner- or manager-chosen icon, overrides the type's icon
  paused?: boolean // this one device's internet is off until someone resumes it
  pausedRate?: number // the rate to restore on resume (mock only)
  thisDevice?: boolean
  firstSeen?: number
  lookups?: string[]
}

export interface Schedule {
  id: string
  name: string
  groupIds: string[]
  days: number[] // 0 = Sunday
  start: string // HH:MM
  end: string
  limit: string // what is limited during a block
  active: boolean
}

export type Override =
  | { blockKey: string; scheduleId: string; kind: 'skip' }
  | { blockKey: string; scheduleId: string; kind: 'end'; at: number }
  | { blockKey: string; scheduleId: string; kind: 'delay'; newStart: number }

export type NodeKind = 'internet' | 'router' | 'switch' | 'ap'
export interface NetNode {
  id: string
  name: string
  kind: NodeKind
  parent?: string
  online: boolean
  location: string
  offlineSince?: number
  port?: number // port on the parent switch or router
  ports?: number // how many ports it has (switches and router)
  speed?: string // negotiated link speed to the parent
}

export interface LinkTest {
  down: number
  up?: number
  at: number
}
export interface Link {
  id: string
  from: string
  to: string
  medium: 'Internet' | 'Ethernet' | 'Wireless backhaul'
  expectedDown: number
  expectedUp?: number
  last?: LinkTest
}

// ---------- time helpers ----------
export const MIN = 60_000
export const HOUR = 60 * MIN
export const DAY = 24 * HOUR

export function startOfDay(t: number) {
  const d = new Date(t)
  d.setHours(0, 0, 0, 0)
  return d.getTime()
}
function hm(s: string) {
  const [h, m] = s.split(':').map(Number)
  return h * 60 + m
}
export function fmtTime(t: number) {
  const d = new Date(t)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
}
const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
export function fmtWhen(t: number, now: number) {
  const dd = Math.round((startOfDay(t) - startOfDay(now)) / DAY)
  if (dd === 0) return fmtTime(t)
  if (dd === 1) return `tomorrow ${fmtTime(t)}`
  if (dd === -1) return `yesterday ${fmtTime(t)}`
  return `${DAYS[new Date(t).getDay()]} ${fmtTime(t)}`
}
export function fmtIn(t: number, now: number) {
  const m = Math.round((t - now) / MIN)
  if (m < 0) return `${fmtDur(-m * MIN)} ago`
  if (m < 1) return 'now'
  return `in ${fmtDur(m * MIN)}`
}
export function fmtDur(ms: number) {
  const m = Math.round(ms / MIN)
  if (m < 60) return `${m} min`
  if (m >= 48 * 60) return `${Math.round(m / 1440)} days`
  const h = Math.floor(m / 60)
  const r = m % 60
  return r ? `${h} h ${r} min` : `${h} h`
}
export function fmtDays(days: number[]) {
  const s = [...days].sort()
  if (s.length === 7) return 'Every day'
  if (s.join() === '1,2,3,4,5') return 'Weekdays'
  if (s.join() === '0,6') return 'Weekends'
  // contiguous run on a week that wraps at Sunday
  for (let start = 0; start < 7; start++) {
    const run = Array.from({ length: s.length }, (_, i) => (start + i) % 7)
    if ([...run].sort().join() === s.join()) return `${DAYS[run[0]]}–${DAYS[run[run.length - 1]]}`
  }
  return s.map((d) => DAYS[d]).join(', ')
}

// ---------- schedule engine ----------
export interface Block {
  key: string
  scheduleId: string
  start: number
  end: number
  origStart: number
  delayed: boolean
  ended: boolean
}

export function blocksOf(s: Schedule, overrides: Override[], now: number): Block[] {
  if (!s.active) return []
  const out: Block[] = []
  const base = startOfDay(now)
  for (let d = -1; d <= 7; d++) {
    const day = new Date(base + d * DAY + 12 * HOUR) // noon dodges DST edges
    day.setHours(0, 0, 0, 0)
    if (!s.days.includes(day.getDay())) continue
    const st = day.getTime() + hm(s.start) * MIN
    let en = day.getTime() + hm(s.end) * MIN
    if (en <= st) en += DAY
    const key = `${s.id}@${st}`
    const b: Block = { key, scheduleId: s.id, start: st, end: en, origStart: st, delayed: false, ended: false }
    let skipped = false
    for (const o of overrides) {
      if (o.blockKey !== key) continue
      if (o.kind === 'skip') skipped = true
      if (o.kind === 'end') { b.end = Math.min(b.end, o.at); b.ended = true }
      if (o.kind === 'delay') { b.start = o.newStart; b.delayed = true }
    }
    if (skipped || b.start >= b.end || b.end <= now) continue
    out.push(b)
  }
  return out.sort((a, b) => a.start - b.start)
}

export const running = (s: Schedule, ov: Override[], now: number) =>
  blocksOf(s, ov, now).find((b) => b.start <= now && now < b.end)
export const upcoming = (s: Schedule, ov: Override[], now: number) =>
  blocksOf(s, ov, now).find((b) => b.start > now)

/** The block that was originally due next but has been skipped, if any. */
export function skippedBlock(s: Schedule, ov: Override[]) {
  return ov.find((o) => o.scheduleId === s.id && o.kind === 'skip')
}

export type GroupState =
  | { kind: 'paused'; since: number }
  | { kind: 'limited'; schedule: Schedule; block: Block }
  | { kind: 'free'; next?: { schedule: Schedule; block: Block } }

export function groupState(g: Group, schedules: Schedule[], ov: Override[], now: number): GroupState {
  if (g.paused) return { kind: 'paused', since: g.pausedAt ?? now }
  const mine = schedules.filter((s) => s.groupIds.includes(g.id))
  for (const s of mine) {
    const b = running(s, ov, now)
    if (b) return { kind: 'limited', schedule: s, block: b }
  }
  let next: { schedule: Schedule; block: Block } | undefined
  for (const s of mine) {
    const b = upcoming(s, ov, now)
    if (b && (!next || b.start < next.block.start)) next = { schedule: s, block: b }
  }
  return { kind: 'free', next }
}

// ---------- the mock household ----------
// Generic, made-up data only. MACs use the documentation range 00-00-5E-00-53-xx (RFC 7042).
const mac = (n: number) => `00:00:5e:00:53:${n.toString(16).padStart(2, '0')}`
const u = (...v: number[]) => v

export function initialNow() {
  const d = new Date()
  d.setHours(20, 50, 0, 0)
  return d.getTime()
}

export function initialState(now: number) {
  const groups: Group[] = [
    { id: 'kids', name: 'Kids', kind: 'normal', paused: false, filtering: 'Kid-safe', icon: '🧒', color: 'bg-amber-400', timeOnline: u(3.1, 2.4, 2.9, 3.5, 4.2, 5.0, 2.2) },
    { id: 'teens', name: 'Teens', kind: 'normal', paused: false, filtering: 'Adult content off', icon: '🧑', color: 'bg-violet-500', timeOnline: u(5.2, 4.8, 6.1, 5.5, 7.4, 8.2, 4.9) },
    { id: 'grownups', name: 'Grown-ups', kind: 'normal', paused: false, filtering: 'Off', icon: '☕', color: 'bg-sky-500', timeOnline: u(9.8, 10.2, 9.1, 11.0, 8.7, 6.4, 7.9) },
    { id: 'home', name: 'Home devices', kind: 'normal', paused: false, filtering: 'Off', icon: '🏠', color: 'bg-emerald-500', timeOnline: u(24, 24, 24, 24, 24, 24, 20.8) },
    { id: 'visitors', name: 'Visitors', kind: 'visitors', paused: false, filtering: 'Adult content off', icon: '🧳', color: 'bg-pink-400', timeOnline: u(0, 0, 2.5, 0, 0, 6.0, 1.2) },
    { id: 'untrusted', name: 'Untrusted', kind: 'untrusted', paused: false, filtering: 'Throttled, isolated, lookups logged', icon: '❔', color: 'bg-slate-400', timeOnline: u(0, 0.3, 0, 0, 1.1, 0, 0.4) },
    { id: 'blackhole', name: 'Black hole', kind: 'blackhole', paused: false, filtering: 'All traffic dropped silently', icon: '🕳️', color: 'bg-slate-900', timeOnline: u(0, 0, 0, 0, 0, 0, 0) },
  ]

  const devices: Device[] = [
    { id: 'd1', name: 'Tablet (small)', type: 'tablet', groupId: 'kids', rate: 0, nodeId: 'ap1', band: '5 GHz', signal: 'Great', mac: mac(0x11), usage: u(1.2, 0.9, 1.4, 1.1, 2.0, 2.8, 0.7) },
    { id: 'd2', name: 'Tablet (big)', type: 'tablet', groupId: 'kids', rate: 0, nodeId: 'ap2', band: '5 GHz', signal: 'Good', mac: mac(0x12), usage: u(0.8, 1.1, 0.6, 1.3, 1.7, 2.2, 0.5) },
    { id: 'd3', name: 'Handheld console', type: 'console', groupId: 'kids', rate: 0, nodeId: 'ap1', band: '5 GHz', signal: 'Good', mac: mac(0x13), usage: u(0.4, 0.2, 0.9, 0.3, 1.5, 3.1, 0.2) },
    { id: 'd4', name: 'Kids\' watch', type: 'watch', groupId: 'kids', rate: 0, nodeId: 'ap1', band: '2.4 GHz', signal: 'Great', mac: mac(0x14), usage: u(0.02, 0.02, 0.03, 0.02, 0.02, 0.01, 0.01) },
    { id: 'd5', name: 'Phone T1', type: 'phone', groupId: 'teens', rate: 4.2, nodeId: 'ap2', band: '5 GHz', signal: 'Good', mac: mac(0x21), usage: u(2.2, 1.9, 3.1, 2.6, 3.0, 4.4, 1.8) },
    { id: 'd6', name: 'Phone T2', type: 'phone', groupId: 'teens', rate: 1.1, nodeId: 'ap2', band: '5 GHz', signal: 'Weak', mac: mac(0x22), usage: u(1.4, 1.6, 2.0, 1.2, 2.5, 3.3, 1.1) },
    { id: 'd7', name: 'Gaming PC', type: 'desktop', groupId: 'teens', rate: 18.5, nodeId: 'sw2', band: 'Wired', signal: 'Wired', port: 4, mac: mac(0x23), usage: u(6.3, 4.1, 9.8, 5.2, 12.4, 15.0, 7.7) },
    { id: 'd8', name: 'Laptop T', type: 'laptop', groupId: 'teens', rate: 0.3, nodeId: 'ap2', band: '5 GHz', signal: 'Good', mac: mac(0x24), usage: u(0.9, 1.3, 0.7, 1.0, 0.6, 0.4, 0.5) },
    { id: 'd9', name: 'Phone A', type: 'phone', groupId: 'grownups', rate: 0.8, nodeId: 'ap1', band: '5 GHz', signal: 'Great', mac: mac(0x31), usage: u(1.0, 1.2, 0.9, 1.4, 1.1, 1.6, 0.8), thisDevice: true },
    { id: 'd10', name: 'Phone B', type: 'phone', groupId: 'grownups', rate: 0.2, nodeId: 'ap1', band: '5 GHz', signal: 'Good', mac: mac(0x32), usage: u(0.7, 0.8, 1.0, 0.6, 0.9, 1.3, 0.4) },
    { id: 'd11', name: 'Work laptop', type: 'laptop', groupId: 'grownups', rate: 2.4, nodeId: 'sw1', band: 'Wired', signal: 'Wired', port: 5, mac: mac(0x33), usage: u(3.2, 4.0, 3.8, 3.5, 2.9, 0.2, 0.1) },
    { id: 'd12', name: 'Laptop B', type: 'laptop', groupId: 'grownups', rate: 0, nodeId: 'ap1', band: '5 GHz', signal: 'Good', mac: mac(0x34), usage: u(0.5, 0.2, 0.4, 0.8, 0.3, 1.1, 0.6) },
    { id: 'd13', name: 'Living room TV', type: 'tv', groupId: 'home', rate: 14.6, nodeId: 'sw2', band: 'Wired', signal: 'Wired', port: 3, mac: mac(0x41), usage: u(8.1, 6.2, 7.5, 9.0, 11.2, 14.8, 5.3) },
    { id: 'd14', name: 'Kitchen speaker', type: 'speaker', groupId: 'home', rate: 0.3, nodeId: 'ap1', band: '2.4 GHz', signal: 'Good', mac: mac(0x42), usage: u(0.3, 0.3, 0.4, 0.3, 0.2, 0.5, 0.2) },
    { id: 'd15', name: 'Thermostat', type: 'iot', groupId: 'home', rate: 0, nodeId: 'ap1', band: '2.4 GHz', signal: 'Good', mac: mac(0x43), usage: u(0.01, 0.01, 0.01, 0.01, 0.01, 0.01, 0.01) },
    { id: 'd16', name: 'Printer', type: 'printer', groupId: 'home', rate: 0, nodeId: 'ap2', band: '2.4 GHz', signal: 'Weak', mac: mac(0x44), usage: u(0, 0.01, 0, 0, 0.02, 0, 0) },
    { id: 'd17', name: 'Robot vacuum', type: 'iot', groupId: 'home', rate: 0, nodeId: 'ap1', band: '2.4 GHz', signal: 'Good', mac: mac(0x45), usage: u(0.05, 0.04, 0.05, 0.05, 0.04, 0.06, 0.03) },
    { id: 'd18', name: 'Doorbell camera', type: 'iot', groupId: 'home', rate: 1.2, nodeId: 'ap3', band: '2.4 GHz', signal: 'Weak', mac: mac(0x46), usage: u(1.8, 1.7, 1.9, 1.8, 1.8, 2.0, 1.1) },
    { id: 'd19', name: 'Guest phone', type: 'phone', groupId: 'visitors', rate: 0.6, nodeId: 'ap1', band: '5 GHz', signal: 'Good', mac: mac(0x51), usage: u(0, 0, 0.4, 0, 0, 1.2, 0.3) },
    { id: 'd20', name: 'android-7f3a', type: 'unknown', groupId: 'untrusted', rate: 0.1, nodeId: 'ap2', band: '5 GHz', signal: 'Good', mac: mac(0x61), usage: u(0, 0, 0, 0, 0, 0, 0.05), firstSeen: now - 12 * MIN, lookups: ['connectivity-check.example.net', 'time.example.org', 'push.example.com', 'video-cdn.example.net'] },
    { id: 'd21', name: 'ESP_3C2A11', type: 'unknown', groupId: 'untrusted', rate: 0, nodeId: 'ap1', band: '2.4 GHz', signal: 'Good', mac: mac(0x62), usage: u(0, 0, 0, 0, 0.01, 0.01, 0.01), firstSeen: now - 3 * DAY, lookups: ['pool.ntp.example.org', 'api.smartplug.example.com'] },
    { id: 'd22', name: 'Old tablet', type: 'tablet', groupId: 'blackhole', rate: 0, nodeId: 'ap1', band: '5 GHz', signal: 'Good', mac: mac(0x71), usage: u(0, 0, 0, 0, 0, 0, 0) },
  ]

  const schedules: Schedule[] = [
    { id: 's1', name: 'Bedtime (kids)', groupIds: ['kids'], days: [0, 1, 2, 3, 4, 5, 6], start: '20:00', end: '07:00', limit: 'All internet', active: true },
    { id: 's2', name: 'School nights', groupIds: ['teens'], days: [0, 1, 2, 3, 4], start: '22:30', end: '06:30', limit: 'All internet', active: true },
    { id: 's3', name: 'Homework', groupIds: ['kids', 'teens'], days: [1, 2, 3, 4, 5], start: '16:00', end: '18:00', limit: 'Social media and games', active: true },
    { id: 's4', name: 'Dinner', groupIds: ['kids', 'teens'], days: [0, 1, 2, 3, 4, 5, 6], start: '18:00', end: '18:45', limit: 'All internet', active: true },
    { id: 's5', name: 'Summer mornings', groupIds: ['teens'], days: [1, 2, 3, 4, 5], start: '08:00', end: '10:00', limit: 'Games', active: false },
  ]

  const nodes: NetNode[] = [
    { id: 'internet', name: 'Internet', kind: 'internet', online: true, location: 'Your provider' },
    { id: 'router', name: 'Router', kind: 'router', parent: 'internet', online: true, location: 'Hall closet', port: 1, ports: 2, speed: '1 Gbps' },
    { id: 'sw1', name: 'Office switch', kind: 'switch', parent: 'router', online: true, location: 'Office', port: 2, ports: 8, speed: '1 Gbps' },
    { id: 'sw2', name: 'Living room switch', kind: 'switch', parent: 'sw1', online: true, location: 'Living room', port: 2, ports: 5, speed: '1 Gbps' },
    { id: 'ap1', name: 'Hallway AP', kind: 'ap', parent: 'sw1', online: true, location: 'Hallway ceiling', port: 3, speed: '1 Gbps' },
    { id: 'ap2', name: 'Upstairs AP', kind: 'ap', parent: 'sw1', online: true, location: 'Upstairs landing', port: 4, speed: '100 Mbps' },
    { id: 'ap3', name: 'Garden AP', kind: 'ap', parent: 'sw2', online: false, location: 'Garden shed', offlineSince: now - 6 * HOUR - 48 * MIN, port: 2, speed: '1 Gbps' },
  ]

  const links: Link[] = [
    { id: 'l-wan', from: 'internet', to: 'router', medium: 'Internet', expectedDown: 500, expectedUp: 100, last: { down: 486, up: 94, at: now - DAY + 22 * MIN } },
    { id: 'l-sw1', from: 'router', to: 'sw1', medium: 'Ethernet', expectedDown: 1000, last: { down: 941, at: now - 2 * DAY } },
    { id: 'l-sw2', from: 'sw1', to: 'sw2', medium: 'Ethernet', expectedDown: 1000, last: { down: 938, at: now - 2 * DAY } },
    { id: 'l-ap1', from: 'sw1', to: 'ap1', medium: 'Ethernet', expectedDown: 1000, last: { down: 936, at: now - 2 * DAY } },
    { id: 'l-ap2', from: 'sw1', to: 'ap2', medium: 'Ethernet', expectedDown: 1000, last: { down: 94, at: now - 2 * DAY } },
    { id: 'l-ap3', from: 'sw2', to: 'ap3', medium: 'Ethernet', expectedDown: 1000, last: { down: 921, at: now - 2 * DAY } },
  ]

  // Download Mbps every 15 minutes over the last 24 h
  const usage24h = Array.from({ length: 96 }, (_, i) => {
    const hour = (i / 4 + 21) % 24
    const evening = hour >= 17 && hour <= 23 ? 60 : hour >= 7 && hour < 17 ? 25 : 4
    return Math.round(evening * (0.6 + 0.8 * Math.abs(Math.sin(i * 1.7))))
  })

  return { groups, devices, schedules, nodes, links, usage24h }
}

export const WIFI = { ssid: 'Example-Home', pass: 'maple-river-copper-42' }

export function linkVerdict(l: Link, nodes: NetNode[]): 'ok' | 'slow' | 'down' | 'untested' {
  const to = nodes.find((n) => n.id === l.to)
  if (to && !to.online) return 'down'
  if (!l.last) return 'untested'
  return l.last.down < l.expectedDown * 0.5 ? 'slow' : 'ok'
}

/** Icons a person can pick for a device. */
export const ICON_CHOICES = ['🧒', '🧑', '☕', '🏠', '🧳', '👪', '👵', '🎓', '📱', '📲', '💻', '🖥️', '📺', '🎮', '🔊', '🔌', '🖨️', '⌚', '📷', '💡', '🚪', '🧹', '🌡️', '🎧', '📚', '🚗', '🐶', '❔']

export const ICON: Record<DeviceType | NodeKind, string> = {
  phone: '📱', tablet: '📲', laptop: '💻', desktop: '🖥️', tv: '📺', console: '🎮', speaker: '🔊', iot: '🔌', printer: '🖨️', watch: '⌚', unknown: '❔',
  internet: '🌐', router: '📦', switch: '🔀', ap: '📡',
}
