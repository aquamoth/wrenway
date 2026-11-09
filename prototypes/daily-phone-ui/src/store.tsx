// PROTOTYPE — in-memory store. Every action is a stub that mutates mock state; nothing persists.
import { createContext, useContext, useEffect, useMemo, useReducer, type ReactNode } from 'react'
import {
  initialNow, initialState, running, upcoming, MIN,
  type Group, type Device, type Schedule, type Override, type NetNode, type Link,
} from './mock'

export type Role = 'owner' | 'manager'
export interface State {
  now: number
  role: Role
  groups: Group[]
  devices: Device[]
  schedules: Schedule[]
  overrides: Override[]
  nodes: NetNode[]
  links: Link[]
  usage24h: number[]
  testing: string[] // link ids queued or running; first one is running
  toast?: { id: number; msg: string }
}

type Action =
  | { t: 'tick'; ms: number }
  | { t: 'role'; role: Role }
  | { t: 'pauseDevice'; deviceId: string }
  | { t: 'resumeDevice'; deviceId: string }
  | { t: 'reset' }
  | { t: 'pause'; groupId: string }
  | { t: 'resume'; groupId: string }
  | { t: 'skip'; scheduleId: string }
  | { t: 'delay'; scheduleId: string }
  | { t: 'end'; scheduleId: string }
  | { t: 'setActive'; scheduleId: string; active: boolean }
  | { t: 'clearOverrides'; scheduleId: string }
  | { t: 'move'; deviceId: string; groupId: string }
  | { t: 'rename'; groupId: string; name: string }
  | { t: 'renameDevice'; deviceId: string; name: string }
  | { t: 'setIcon'; deviceId: string; icon: string }
  | { t: 'setGroupIcon'; groupId: string; icon: string }
  | { t: 'saveSchedule'; schedule: Schedule }
  | { t: 'deleteSchedule'; scheduleId: string }
  | { t: 'addGroup'; name: string }
  | { t: 'test'; linkIds: string[] }
  | { t: 'testDone'; linkId: string }
  | { t: 'toast'; msg: string }
  | { t: 'load'; state: State }

function fresh(): State {
  const now = initialNow()
  return { now, role: 'manager', overrides: [], testing: [], ...initialState(now) }
}

const nameOf = (s: State, id: string) => s.groups.find((g) => g.id === id)?.name ?? id
const sched = (s: State, id: string) => s.schedules.find((x) => x.id === id)!

function reduce(s: State, a: Action): State {
  const toast = (msg: string) => ({ id: Date.now() + Math.random(), msg })
  switch (a.t) {
    case 'tick':
      return { ...s, now: s.now + a.ms, overrides: s.overrides }
    case 'role':
      return { ...s, role: a.role, toast: toast(`Viewing as ${a.role}`) }
    case 'pauseDevice': {
      const dv = s.devices.find((x) => x.id === a.deviceId)!
      return { ...s, devices: s.devices.map((x) => (x.id === a.deviceId ? { ...x, paused: true, pausedRate: x.rate, rate: 0 } : x)), toast: toast(`${dv.name} paused`) }
    }
    case 'resumeDevice': {
      const dv = s.devices.find((x) => x.id === a.deviceId)!
      return { ...s, devices: s.devices.map((x) => (x.id === a.deviceId ? { ...x, paused: false, rate: x.pausedRate ?? 0 } : x)), toast: toast(`${dv.name} resumed`) }
    }
    case 'reset':
      return { ...fresh(), role: s.role, toast: toast('Reset to 20:50 with fresh mock data') }
    case 'pause':
      return { ...s, groups: s.groups.map((g) => (g.id === a.groupId ? { ...g, paused: true, pausedAt: s.now } : g)), toast: toast(`${nameOf(s, a.groupId)} paused`) }
    case 'resume':
      return { ...s, groups: s.groups.map((g) => (g.id === a.groupId ? { ...g, paused: false } : g)), toast: toast(`${nameOf(s, a.groupId)} resumed`) }
    case 'skip': {
      const b = upcoming(sched(s, a.scheduleId), s.overrides, s.now)
      if (!b) return s
      return { ...s, overrides: [...s.overrides, { blockKey: b.key, scheduleId: a.scheduleId, kind: 'skip' }], toast: toast(`${sched(s, a.scheduleId).name}: next block skipped`) }
    }
    case 'delay': {
      const sc = sched(s, a.scheduleId)
      const b = running(sc, s.overrides, s.now) ?? upcoming(sc, s.overrides, s.now)
      if (!b) return s
      const newStart = Math.max(b.start, s.now) + 30 * MIN
      const ov = s.overrides.filter((o) => !(o.blockKey === b.key && o.kind === 'delay'))
      return { ...s, overrides: [...ov, { blockKey: b.key, scheduleId: a.scheduleId, kind: 'delay', newStart }], toast: toast(`${sc.name}: delayed 30 min`) }
    }
    case 'end': {
      const sc = sched(s, a.scheduleId)
      const b = running(sc, s.overrides, s.now)
      if (!b) return s
      return { ...s, overrides: [...s.overrides, { blockKey: b.key, scheduleId: a.scheduleId, kind: 'end', at: s.now }], toast: toast(`${sc.name}: ended for now`) }
    }
    case 'setActive':
      return { ...s, schedules: s.schedules.map((x) => (x.id === a.scheduleId ? { ...x, active: a.active } : x)), toast: toast(`${sched(s, a.scheduleId).name} ${a.active ? 'activated' : 'deactivated'}`) }
    case 'clearOverrides':
      return { ...s, overrides: s.overrides.filter((o) => o.scheduleId !== a.scheduleId), toast: toast(`${sched(s, a.scheduleId).name}: back to normal`) }
    case 'move': {
      const d = s.devices.find((x) => x.id === a.deviceId)!
      const verb = d.groupId === 'untrusted' ? 'Promoted' : 'Moved'
      const since = a.groupId === 'untrusted' ? s.now : undefined
      return { ...s, devices: s.devices.map((x) => (x.id === a.deviceId ? { ...x, groupId: a.groupId, untrustedSince: since } : x)), toast: toast(`${verb} ${d.name} to ${nameOf(s, a.groupId)}`) }
    }
    case 'rename':
      return { ...s, groups: s.groups.map((g) => (g.id === a.groupId ? { ...g, name: a.name } : g)) }
    case 'renameDevice':
      return { ...s, devices: s.devices.map((x) => (x.id === a.deviceId ? { ...x, name: a.name } : x)) }
    case 'setIcon':
      return { ...s, devices: s.devices.map((x) => (x.id === a.deviceId ? { ...x, icon: a.icon } : x)), toast: toast('Icon changed') }
    case 'setGroupIcon':
      return { ...s, groups: s.groups.map((g) => (g.id === a.groupId ? { ...g, icon: a.icon } : g)), toast: toast('Icon changed') }
    case 'saveSchedule': {
      const exists = s.schedules.some((x) => x.id === a.schedule.id)
      const schedules = exists ? s.schedules.map((x) => (x.id === a.schedule.id ? a.schedule : x)) : [...s.schedules, a.schedule]
      // Editing a schedule drops its pending overrides: the blocks they pointed at may be gone.
      const overrides = exists ? s.overrides.filter((o) => o.scheduleId !== a.schedule.id) : s.overrides
      return { ...s, schedules, overrides, toast: toast(`${a.schedule.name} ${exists ? 'saved' : 'created'}`) }
    }
    case 'deleteSchedule':
      return { ...s, schedules: s.schedules.filter((x) => x.id !== a.scheduleId), overrides: s.overrides.filter((o) => o.scheduleId !== a.scheduleId), toast: toast(`${sched(s, a.scheduleId).name} deleted`) }
    case 'addGroup': {
      const colors = ['bg-orange-400', 'bg-teal-500', 'bg-lime-500', 'bg-rose-400', 'bg-indigo-400']
      const g = { id: `g${Date.now()}`, name: a.name, icon: '👪', kind: 'normal' as const, paused: false, filtering: 'Off', color: colors[s.groups.length % colors.length], timeOnline: [0, 0, 0, 0, 0, 0, 0] }
      const i = s.groups.findIndex((x) => x.kind === 'visitors')
      return { ...s, groups: [...s.groups.slice(0, i), g, ...s.groups.slice(i)], toast: toast(`Group ${a.name} created`) }
    }
    case 'test': {
      const q = [...s.testing, ...a.linkIds.filter((id) => !s.testing.includes(id))]
      return { ...s, testing: q }
    }
    case 'testDone': {
      const l = s.links.find((x) => x.id === a.linkId)!
      const to = s.nodes.find((n) => n.id === l.to)!
      const jitter = 0.9 + Math.random() * 0.08
      const down = !to.online ? 0 : l.id === 'l-ap2' ? 93 + Math.round(Math.random() * 3) : Math.round(l.expectedDown * jitter)
      const up = l.expectedUp ? Math.round(l.expectedUp * jitter) : undefined
      const links = s.links.map((x) => (x.id === a.linkId ? { ...x, last: { down, up, at: s.now } } : x))
      const testing = s.testing.filter((id) => id !== a.linkId)
      return { ...s, links, testing, toast: testing.length ? s.toast : toast('Speed test finished') }
    }
    case 'toast':
      return { ...s, toast: toast(a.msg) }
    case 'load':
      return a.state
  }
}

const Ctx = createContext<{ s: State; d: (a: Action) => void } | null>(null)

export function StoreProvider({ children, init }: { children: ReactNode; init?: () => State }) {
  const [s, d] = useReducer(reduce, undefined, init ?? fresh)

  // Real-time clock from the simulated start
  useEffect(() => {
    let last = Date.now()
    const iv = setInterval(() => {
      const n = Date.now()
      d({ t: 'tick', ms: n - last })
      last = n
    }, 5000)
    return () => clearInterval(iv)
  }, [])

  // Run queued speed tests one at a time
  const head = s.testing[0]
  useEffect(() => {
    if (!head) return
    const to = setTimeout(() => d({ t: 'testDone', linkId: head }), head === 'l-wan' ? 4000 : 1800)
    return () => clearTimeout(to)
  }, [head])

  const v = useMemo(() => ({ s, d }), [s])
  return <Ctx.Provider value={v}>{children}</Ctx.Provider>
}

export function useStore() {
  const v = useContext(Ctx)
  if (!v) throw new Error('no store')
  return v
}
