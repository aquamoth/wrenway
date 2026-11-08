// PROTOTYPE — shared primitives and the detail sheets every variant can open.
// Variants own their layout and navigation; only the depth-two detail views are shared.
import { useEffect, useState, type ReactNode } from 'react'
import QRCode from 'qrcode'
import { useStore, type State } from './store'
import {
  ICON, WIFI, VISITOR_WIFI, DAY, fmtDays, fmtDur, fmtIn, fmtTime, fmtWhen, groupState, linkVerdict, running, upcoming,
  type Device, type Group, type Link, type Schedule,
} from './mock'

export const cx = (...c: (string | false | undefined | null)[]) => c.filter(Boolean).join(' ')

// ---------- derived values ----------
export const activeDevices = (s: State) => s.devices.filter((d) => d.groupId !== 'blackhole' && (d.rate > 0 || d.usage[6] > 0.02))
export const totalRate = (s: State) => Math.round(s.devices.filter((d) => d.groupId !== 'blackhole').reduce((a, d) => a + d.rate, 0) * 10) / 10
export const aps = (s: State) => s.nodes.filter((n) => n.kind === 'ap')
export const devicesIn = (s: State, gid: string) => s.devices.filter((d) => d.groupId === gid)
export const groupById = (s: State, id: string) => s.groups.find((g) => g.id === id)!
export const userGroups = (s: State) => s.groups.filter((g) => g.kind !== 'blackhole' && g.kind !== 'untrusted')
export const familyGroups = (s: State) => s.groups.filter((g) => g.kind === 'normal' || g.kind === 'visitors')
export const linkFor = (s: State, nodeId: string) => s.links.find((l) => l.to === nodeId)
export const problems = (s: State) => {
  const out: { id: string; text: string; detail: string; tone: 'red' | 'amber' }[] = []
  for (const n of s.nodes) if (!n.online) out.push({ id: n.id, text: `${n.name} is offline`, detail: `Since ${fmtWhen(n.offlineSince ?? s.now, s.now)}`, tone: 'red' })
  for (const l of s.links) if (linkVerdict(l, s.nodes) === 'slow') {
    const to = s.nodes.find((n) => n.id === l.to)!
    out.push({ id: l.id, text: `Slow link to ${to.name}`, detail: `${l.last!.down} of ${l.expectedDown} Mbps`, tone: 'amber' })
  }
  return out
}

export function stateText(s: State, g: Group) {
  const st = groupState(g, s.schedules, s.overrides, s.now)
  if (st.kind === 'paused') return { tone: 'red' as const, short: 'Paused', long: `Paused ${fmtIn(st.since, s.now).replace(' ago', '')} ago, until someone resumes` }
  if (st.kind === 'limited') return { tone: 'amber' as const, short: st.schedule.name, long: `${st.schedule.name}: ${st.schedule.limit.toLowerCase()} off until ${fmtWhen(st.block.end, s.now)}` }
  if (st.next) return { tone: 'green' as const, short: 'Online', long: `Online · ${st.next.schedule.name} ${fmtIn(st.next.block.start, s.now)}` }
  return { tone: 'green' as const, short: 'Online', long: 'Online · no schedule' }
}

// ---------- primitives ----------
export function Btn({ children, onClick, tone = 'soft', className, disabled }: { children: ReactNode; onClick?: () => void; tone?: 'primary' | 'soft' | 'ghost' | 'danger' | 'dark'; className?: string; disabled?: boolean }) {
  const t = {
    primary: 'bg-blue-600 text-white active:bg-blue-700',
    soft: 'bg-slate-100 text-slate-900 active:bg-slate-200',
    ghost: 'text-blue-600 active:bg-blue-50',
    danger: 'bg-red-600 text-white active:bg-red-700',
    dark: 'bg-slate-900 text-white active:bg-slate-700',
  }[tone]
  return (
    <button disabled={disabled} onClick={onClick} className={cx('min-h-11 rounded-xl px-4 text-sm font-semibold disabled:opacity-40', t, className)}>
      {children}
    </button>
  )
}

export function Dot({ tone }: { tone: 'green' | 'amber' | 'red' | 'grey' }) {
  const c = { green: 'bg-emerald-500', amber: 'bg-amber-500', red: 'bg-red-500', grey: 'bg-slate-300' }[tone]
  return <span className={cx('inline-block size-2.5 shrink-0 rounded-full', c)} />
}

export function Bars({ values, labels, color = 'bg-blue-500', unit = '', max }: { values: number[]; labels?: string[]; color?: string; unit?: string; max?: number }) {
  const m = max ?? Math.max(1, ...values)
  return (
    <div>
      <div className="flex h-24 items-end gap-1.5">
        {values.map((v, i) => (
          <div key={i} className="flex flex-1 flex-col items-center justify-end">
            <div className="mb-0.5 text-[10px] text-slate-500">{v ? `${Math.round(v * 10) / 10}${unit}` : ''}</div>
            <div className={cx('w-full rounded-t', color, i === values.length - 1 && 'opacity-60')} style={{ height: `${(v / m) * 72}px` }} />
          </div>
        ))}
      </div>
      {labels && (
        <div className="mt-1 flex gap-1.5">
          {labels.map((l, i) => <div key={i} className="flex-1 text-center text-[10px] text-slate-500">{l}</div>)}
        </div>
      )}
    </div>
  )
}

export function Spark({ values, className = 'h-16' }: { values: number[]; className?: string }) {
  const m = Math.max(1, ...values)
  const pts = values.map((v, i) => `${(i / (values.length - 1)) * 100},${40 - (v / m) * 38}`).join(' ')
  return (
    <svg viewBox="0 0 100 40" preserveAspectRatio="none" className={cx('w-full', className)}>
      <polygon points={`0,40 ${pts} 100,40`} className="fill-blue-100" />
      <polyline points={pts} className="fill-none stroke-blue-500" strokeWidth="0.8" vectorEffect="non-scaling-stroke" />
    </svg>
  )
}

export function Qr({ text, className = 'size-48' }: { text: string; className?: string }) {
  const [svg, setSvg] = useState('')
  useEffect(() => { QRCode.toString(text, { type: 'svg', margin: 1 }).then(setSvg) }, [text])
  return <div className={className} dangerouslySetInnerHTML={{ __html: svg }} />
}

export const dayLabels = (now: number) => Array.from({ length: 7 }, (_, i) => (i === 6 ? 'Today' : ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'][new Date(now - (6 - i) * DAY).getDay()]))

export function Section({ title, action, children, className }: { title: string; action?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={cx('mt-6', className)}>
      <div className="mb-2 flex items-center justify-between px-1">
        <h2 className="text-xs font-bold uppercase tracking-wide text-slate-500">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  )
}

export function Card({ children, className, onClick }: { children: ReactNode; className?: string; onClick?: () => void }) {
  return <div onClick={onClick} className={cx('rounded-2xl bg-white p-4 shadow-sm', onClick && 'cursor-pointer active:bg-slate-50', className)}>{children}</div>
}

// ---------- sheets ----------
export type SheetRef =
  | { k: 'device'; id: string }
  | { k: 'group'; id: string }
  | { k: 'schedule'; id: string }
  | { k: 'node'; id: string }
  | { k: 'share' } | { k: 'visitors' } | { k: 'network' } | { k: 'devices'; groupId?: string } | { k: 'monitor' } | { k: 'untrusted' }

export function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  useEffect(() => {
    const h = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', h)
    document.body.style.overflow = 'hidden'
    return () => { window.removeEventListener('keydown', h); document.body.style.overflow = '' }
  }, [onClose])
  return (
    <div className="fixed inset-0 z-40 flex items-end justify-center bg-black/40 md:items-center" onClick={onClose}>
      <div onClick={(e) => e.stopPropagation()} className="pb-safe flex max-h-[92dvh] w-full flex-col rounded-t-3xl bg-slate-50 md:max-w-lg md:rounded-3xl">
        <div className="flex items-center justify-between px-5 pt-4 pb-2">
          <h2 className="text-lg font-bold">{title}</h2>
          <button onClick={onClose} className="size-9 rounded-full bg-slate-200 text-slate-600">✕</button>
        </div>
        <div className="overflow-y-auto px-5 pb-8">{children}</div>
      </div>
    </div>
  )
}

export function SheetHost({ sheet, open, close }: { sheet: SheetRef | null; open: (r: SheetRef) => void; close: () => void }) {
  const { s } = useStore()
  if (!sheet) return null
  switch (sheet.k) {
    case 'device': return <Sheet title={s.devices.find((d) => d.id === sheet.id)!.name} onClose={close}><DeviceDetail id={sheet.id} /></Sheet>
    case 'group': return <Sheet title={groupById(s, sheet.id).name} onClose={close}><GroupDetail id={sheet.id} open={open} /></Sheet>
    case 'schedule': return <Sheet title={s.schedules.find((x) => x.id === sheet.id)!.name} onClose={close}><ScheduleDetail id={sheet.id} /></Sheet>
    case 'node': return <Sheet title={s.nodes.find((n) => n.id === sheet.id)!.name} onClose={close}><NodeDetail id={sheet.id} open={open} /></Sheet>
    case 'share': return <Sheet title="Share Wi-Fi" onClose={close}><ShareWifi /></Sheet>
    case 'visitors': return <Sheet title="Visitors" onClose={close}><VisitorsPanel open={open} /></Sheet>
    case 'network': return <Sheet title="Network" onClose={close}><NetworkPanel open={open} /></Sheet>
    case 'devices': return <Sheet title="Devices" onClose={close}><DevicesPanel open={open} groupId={sheet.groupId} /></Sheet>
    case 'monitor': return <Sheet title="Monitoring" onClose={close}><MonitorPanel /></Sheet>
    case 'untrusted': return <Sheet title="New devices" onClose={close}><UntrustedPanel open={open} /></Sheet>
  }
}

export function useSheet() {
  const [sheet, setSheet] = useState<SheetRef | null>(null)
  return { sheet, open: setSheet, close: () => setSheet(null) }
}

// ---------- device ----------
export function DeviceRow({ d, onClick, showGroup }: { d: Device; onClick: () => void; showGroup?: boolean }) {
  const { s } = useStore()
  return (
    <button onClick={onClick} className="flex w-full items-center gap-3 px-1 py-2.5 text-left active:bg-slate-100">
      <span className="text-2xl">{ICON[d.type]}</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">
          {d.name} {d.thisDevice && <span className="ml-1 rounded bg-blue-100 px-1.5 text-[11px] font-semibold text-blue-700">this device</span>}
        </span>
        <span className="block truncate text-xs text-slate-500">
          {showGroup && `${groupById(s, d.groupId).name} · `}{d.band === 'Wired' ? 'Wired' : `${d.band} · ${d.signal}`}
        </span>
      </span>
      <span className="text-right text-sm tabular-nums text-slate-600">{d.rate ? `${d.rate} Mbps` : '—'}</span>
    </button>
  )
}

export function MoveTo({ d }: { d: Device }) {
  const { s, d: dispatch } = useStore()
  const targets = s.groups.filter((g) => g.id !== d.groupId && g.kind !== 'untrusted' && (g.kind !== 'blackhole' || s.role === 'owner'))
  return (
    <div className="flex flex-wrap gap-2">
      {targets.map((g) => (
        <button key={g.id} onClick={() => dispatch({ t: 'move', deviceId: d.id, groupId: g.id })}
          className={cx('flex min-h-11 items-center gap-2 rounded-xl px-3 text-sm font-medium', g.kind === 'blackhole' ? 'bg-slate-900 text-white' : 'bg-white shadow-sm active:bg-slate-100')}>
          <span className={cx('size-3 rounded-full', g.color)} />{g.name}
        </button>
      ))}
    </div>
  )
}

function DeviceDetail({ id }: { id: string }) {
  const { s } = useStore()
  const d = s.devices.find((x) => x.id === id)!
  const g = groupById(s, d.groupId)
  const node = s.nodes.find((n) => n.id === d.nodeId)!
  return (
    <div>
      <div className="flex items-center gap-3">
        <span className="text-5xl">{ICON[d.type]}</span>
        <div>
          <div className="flex items-center gap-2 text-sm"><span className={cx('size-3 rounded-full', g.color)} />{g.name}</div>
          {d.thisDevice && <div className="text-xs font-semibold text-blue-700">This is the phone you're holding</div>}
          {d.firstSeen && <div className="text-xs text-slate-500">First seen {fmtIn(d.firstSeen, s.now)}</div>}
        </div>
      </div>
      {g.kind === 'untrusted' && (
        <Card className="mt-4 border border-amber-200 bg-amber-50">
          <div className="text-sm">The appliance doesn't recognise this device. It has slow internet and can't reach anything at home while you decide.</div>
        </Card>
      )}
      {g.kind === 'blackhole' && (
        <Card className="mt-4 bg-slate-900 text-white"><div className="text-sm">Looks online to itself. Every packet is logged and dropped.</div></Card>
      )}
      <Section title={g.kind === 'untrusted' ? 'Promote to' : 'Move to'}><MoveTo d={d} /></Section>
      {d.lookups && (
        <Section title="Recent lookups">
          <Card className="space-y-1 font-mono text-xs">{d.lookups.map((l) => <div key={l}>{l}</div>)}</Card>
        </Section>
      )}
      <Section title="Usage, last 7 days"><Card><Bars values={d.usage} labels={dayLabels(s.now)} unit="" /><div className="mt-1 text-right text-[10px] text-slate-400">GB per day</div></Card></Section>
      <Section title="Details">
        <Card className="divide-y divide-slate-100 py-1 text-sm">
          {[
            ['Type', d.type],
            ['Connected to', node.name],
            ['Band', d.band],
            ['Link quality', d.signal],
            ['Right now', d.rate ? `${d.rate} Mbps` : 'Idle'],
            ['MAC', d.mac],
          ].map(([k, v]) => (
            <div key={k} className="flex justify-between py-2"><span className="text-slate-500">{k}</span><span className="font-medium">{v}</span></div>
          ))}
        </Card>
      </Section>
    </div>
  )
}

// ---------- groups and schedules ----------
export function PauseButton({ g, big }: { g: Group; big?: boolean }) {
  const { d } = useStore()
  return g.paused ? (
    <button onClick={(e) => { e.stopPropagation(); d({ t: 'resume', groupId: g.id }) }}
      className={cx('rounded-full bg-red-600 font-semibold text-white active:bg-red-700', big ? 'min-h-14 w-full text-base' : 'min-h-10 px-4 text-sm')}>
      ▶ Resume
    </button>
  ) : (
    <button onClick={(e) => { e.stopPropagation(); d({ t: 'pause', groupId: g.id }) }}
      className={cx('rounded-full bg-slate-900 font-semibold text-white active:bg-slate-700', big ? 'min-h-14 w-full text-base' : 'min-h-10 px-4 text-sm')}>
      ⏸ Pause
    </button>
  )
}

export function ScheduleActions({ sc, compact }: { sc: Schedule; compact?: boolean }) {
  const { s, d } = useStore()
  const run = running(sc, s.overrides, s.now)
  const next = upcoming(sc, s.overrides, s.now)
  const has = s.overrides.some((o) => o.scheduleId === sc.id)
  if (!sc.active) return <Btn onClick={() => d({ t: 'setActive', scheduleId: sc.id, active: true })}>Activate</Btn>
  return (
    <div className="flex flex-wrap gap-2">
      {run && <Btn tone="primary" onClick={() => d({ t: 'end', scheduleId: sc.id })}>End now</Btn>}
      {(run || next) && <Btn onClick={() => d({ t: 'delay', scheduleId: sc.id })}>{run ? '+30 min online' : 'Delay 30 min'}</Btn>}
      {next && !run && <Btn onClick={() => d({ t: 'skip', scheduleId: sc.id })}>Skip {fmtWhen(next.start, s.now)}</Btn>}
      {!compact && has && <Btn tone="ghost" onClick={() => d({ t: 'clearOverrides', scheduleId: sc.id })}>Undo changes</Btn>}
      {!compact && <Btn tone="ghost" onClick={() => d({ t: 'setActive', scheduleId: sc.id, active: false })}>Deactivate</Btn>}
    </div>
  )
}

export function scheduleLine(s: State, sc: Schedule) {
  if (!sc.active) return 'Deactivated'
  const run = running(sc, s.overrides, s.now)
  if (run) return `Running until ${fmtWhen(run.end, s.now)}${run.ended ? '' : ''}`
  const next = upcoming(sc, s.overrides, s.now)
  if (!next) return 'Nothing coming up'
  return `Next ${fmtWhen(next.start, s.now)}${next.delayed ? ' (delayed)' : ''}`
}

function ScheduleDetail({ id }: { id: string }) {
  const { s } = useStore()
  const sc = s.schedules.find((x) => x.id === id)!
  const ov = s.overrides.filter((o) => o.scheduleId === id)
  return (
    <div className={cx(!sc.active && 'opacity-80')}>
      <div className="text-3xl font-bold tabular-nums">{sc.start}–{sc.end}</div>
      <div className="text-sm text-slate-600">{fmtDays(sc.days)} · {sc.limit} off</div>
      <div className="mt-2 flex flex-wrap gap-1.5">
        {sc.groupIds.map((gid) => { const g = groupById(s, gid); return <span key={gid} className="flex items-center gap-1.5 rounded-full bg-white px-2.5 py-1 text-xs shadow-sm"><span className={cx('size-2.5 rounded-full', g.color)} />{g.name}</span> })}
      </div>
      <Card className="mt-4"><div className="font-medium">{scheduleLine(s, sc)}</div>
        {ov.length > 0 && <ul className="mt-1 list-disc pl-5 text-sm text-slate-600">{ov.map((o, i) => <li key={i}>{o.kind === 'skip' ? 'Next block skipped' : o.kind === 'end' ? `Ended early at ${fmtTime(o.at)}` : `Starts at ${fmtTime(o.newStart)} instead`}</li>)}</ul>}
      </Card>
      <div className="mt-4"><ScheduleActions sc={sc} /></div>
      <p className="mt-4 text-xs text-slate-500">Changes here end by themselves and never edit the schedule. They affect every group the schedule covers.</p>
    </div>
  )
}

function GroupDetail({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s, d } = useStore()
  const g = groupById(s, id)
  const st = stateText(s, g)
  const scheds = s.schedules.filter((x) => x.groupIds.includes(id))
  const [editing, setEditing] = useState(false)
  return (
    <div>
      <div className="flex items-center gap-2"><Dot tone={st.tone} /><span className="text-sm">{st.long}</span></div>
      <div className="mt-4"><PauseButton g={g} big /></div>
      {scheds.length > 0 && (
        <Section title="Schedules">
          <div className="space-y-2">
            {scheds.map((sc) => (
              <Card key={sc.id} className={cx(!sc.active && 'opacity-50')}>
                <button className="w-full text-left" onClick={() => open({ k: 'schedule', id: sc.id })}>
                  <div className="flex justify-between"><span className="font-semibold">{sc.name}</span><span className="tabular-nums text-sm text-slate-600">{sc.start}–{sc.end}</span></div>
                  <div className="text-xs text-slate-500">{fmtDays(sc.days)} · {sc.limit} · {scheduleLine(s, sc)}</div>
                </button>
                <div className="mt-3"><ScheduleActions sc={sc} compact /></div>
              </Card>
            ))}
          </div>
        </Section>
      )}
      <Section title={`Devices (${devicesIn(s, id).length})`} action={s.role === 'owner' && <button className="text-sm font-semibold text-blue-600" onClick={() => setEditing(!editing)}>{editing ? 'Done' : 'Edit group'}</button>}>
        {editing && (
          <Card className="mb-2 space-y-3">
            <label className="block text-sm">Name
              <input value={g.name} onChange={(e) => d({ t: 'rename', groupId: id, name: e.target.value })} className="mt-1 block w-full rounded-lg border border-slate-300 px-3 py-2" />
            </label>
            <div className="text-sm text-slate-500">Tap a device to move it into {g.name}:</div>
            {s.devices.filter((x) => x.groupId !== id && x.groupId !== 'blackhole').map((x) => (
              <button key={x.id} onClick={() => d({ t: 'move', deviceId: x.id, groupId: id })} className="flex w-full items-center gap-2 text-left text-sm">
                <span className="size-5 rounded border border-slate-300" />{ICON[x.type]} {x.name}<span className="text-slate-400">· {groupById(s, x.groupId).name}</span>
              </button>
            ))}
          </Card>
        )}
        <Card className="divide-y divide-slate-100 py-1">{devicesIn(s, id).map((x) => <DeviceRow key={x.id} d={x} onClick={() => open({ k: 'device', id: x.id })} />)}</Card>
      </Section>
      <Section title="Time online"><Card><Bars values={g.timeOnline} labels={dayLabels(s.now)} unit="h" color={g.color} max={24} /></Card></Section>
      <p className="mt-4 text-xs text-slate-500">Filtering: {g.filtering}</p>
    </div>
  )
}

// ---------- network ----------
export function verdictTone(v: ReturnType<typeof linkVerdict>) {
  return v === 'ok' ? 'green' : v === 'slow' ? 'amber' : v === 'down' ? 'red' : 'grey'
}

export function LinkRow({ l }: { l: Link }) {
  const { s, d } = useStore()
  const from = s.nodes.find((n) => n.id === l.from)!
  const to = s.nodes.find((n) => n.id === l.to)!
  const v = linkVerdict(l, s.nodes)
  const busy = s.testing.includes(l.id)
  return (
    <div className="flex items-center gap-3 py-2.5">
      <Dot tone={verdictTone(v)} />
      <div className="min-w-0 flex-1">
        <div className="truncate text-sm font-medium">{from.name} → {to.name}</div>
        <div className="text-xs text-slate-500">
          {busy ? (s.testing[0] === l.id ? 'Testing…' : 'Waiting…') : l.last ? `${v === 'down' ? 'No answer' : `${l.last.down}${l.last.up ? ` ↓ ${l.last.up} ↑` : ''} Mbps`} · ${fmtWhen(l.last.at, s.now)}` : 'Not tested'}
          {v === 'slow' && !busy && ' · expected ~' + l.expectedDown}
        </div>
      </div>
      <button disabled={busy} onClick={() => d({ t: 'test', linkIds: [l.id] })} className="min-h-10 rounded-lg px-3 text-sm font-semibold text-blue-600 disabled:opacity-40">Test</button>
    </div>
  )
}

export function InternetCard() {
  const { s, d } = useStore()
  const wan = s.links.find((l) => l.id === 'l-wan')!
  const busy = s.testing.includes('l-wan')
  return (
    <Card>
      <div className="flex items-start justify-between">
        <div>
          <div className="text-xs font-semibold uppercase text-slate-500">Internet speed</div>
          {busy ? <div className="mt-2 animate-pulse text-2xl font-bold">Testing…</div> : (
            <div className="mt-1 flex gap-6">
              <div><div className="text-3xl font-bold tabular-nums">{wan.last?.down}</div><div className="text-xs text-slate-500">Mbps down</div></div>
              <div><div className="text-3xl font-bold tabular-nums">{wan.last?.up}</div><div className="text-xs text-slate-500">Mbps up</div></div>
            </div>
          )}
          <div className="mt-1 text-xs text-slate-500">{wan.last && `Great for streaming 4K · tested ${fmtWhen(wan.last.at, s.now)}`}</div>
        </div>
        <Btn tone="primary" disabled={busy} onClick={() => d({ t: 'test', linkIds: ['l-wan'] })}>Test</Btn>
      </div>
      <div className="mt-3 text-xs font-semibold text-slate-500">Last 24 hours</div>
      <Spark values={s.usage24h} />
    </Card>
  )
}

export function NetworkPanel({ open }: { open: (r: SheetRef) => void }) {
  const { s, d } = useStore()
  return (
    <div>
      <InternetCard />
      <Section title="Router, switches and access points">
        <Card className="divide-y divide-slate-100 py-1">
          {s.nodes.filter((n) => n.kind !== 'internet').map((n) => (
            <button key={n.id} onClick={() => open({ k: 'node', id: n.id })} className="flex w-full items-center gap-3 py-2.5 text-left">
              <span className="text-xl">{ICON[n.kind]}</span>
              <span className="flex-1"><span className="block text-sm font-medium">{n.name}</span><span className="block text-xs text-slate-500">{n.location} · {s.devices.filter((x) => x.nodeId === n.id).length} devices</span></span>
              <Dot tone={n.online ? 'green' : 'red'} /><span className="w-14 text-xs text-slate-600">{n.online ? 'Online' : 'Offline'}</span>
            </button>
          ))}
        </Card>
      </Section>
      <Section title="Every link" action={<button className="text-sm font-semibold text-blue-600" onClick={() => d({ t: 'test', linkIds: s.links.map((l) => l.id) })}>Test all</button>}>
        <Card className="divide-y divide-slate-100 py-1">{s.links.map((l) => <LinkRow key={l.id} l={l} />)}</Card>
      </Section>
    </div>
  )
}

function NodeDetail({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s } = useStore()
  const n = s.nodes.find((x) => x.id === id)!
  const l = linkFor(s, id)
  const devs = s.devices.filter((x) => x.nodeId === id)
  return (
    <div>
      <div className="flex items-center gap-2"><Dot tone={n.online ? 'green' : 'red'} /><span>{n.online ? 'Online' : `Offline since ${fmtWhen(n.offlineSince ?? s.now, s.now)}`}</span></div>
      <div className="text-sm text-slate-500">{n.location}</div>
      {l && <Section title="Link to it"><Card className="py-1"><LinkRow l={l} /></Card></Section>}
      {devs.length > 0 && <Section title={`Connected devices (${devs.length})`}><Card className="divide-y divide-slate-100 py-1">{devs.map((x) => <DeviceRow key={x.id} d={x} showGroup onClick={() => open({ k: 'device', id: x.id })} />)}</Card></Section>}
    </div>
  )
}

// ---------- devices ----------
export function DevicesPanel({ open, groupId }: { open: (r: SheetRef) => void; groupId?: string }) {
  const { s } = useStore()
  const [q, setQ] = useState('')
  const [sort, setSort] = useState<'rate' | 'name' | 'group'>('rate')
  let list = s.devices.filter((d) => (!groupId || d.groupId === groupId) && d.name.toLowerCase().includes(q.toLowerCase()))
  list = [...list].sort((a, b) => sort === 'rate' ? b.rate - a.rate : sort === 'name' ? a.name.localeCompare(b.name) : a.groupId.localeCompare(b.groupId))
  return (
    <div>
      <div className="text-sm text-slate-600">{activeDevices(s).length} active · {totalRate(s)} Mbps right now</div>
      <div className="mt-2 flex gap-2">
        <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Search" className="min-h-11 min-w-0 flex-1 rounded-xl border border-slate-200 bg-white px-3" />
        <select value={sort} onChange={(e) => setSort(e.target.value as typeof sort)} className="min-h-11 rounded-xl border border-slate-200 bg-white px-2 text-sm">
          <option value="rate">By speed</option><option value="name">By name</option><option value="group">By group</option>
        </select>
      </div>
      <Card className="mt-3 divide-y divide-slate-100 py-1">{list.map((d) => <DeviceRow key={d.id} d={d} showGroup onClick={() => open({ k: 'device', id: d.id })} />)}</Card>
    </div>
  )
}

export function UntrustedPanel({ open }: { open: (r: SheetRef) => void }) {
  const { s } = useStore()
  const list = devicesIn(s, 'untrusted')
  if (!list.length) return <p className="text-slate-500">No unknown devices right now.</p>
  return (
    <div className="space-y-3">
      {list.map((d) => (
        <Card key={d.id}>
          <button onClick={() => open({ k: 'device', id: d.id })} className="flex w-full items-center gap-3 text-left">
            <span className="text-3xl">{ICON[d.type]}</span>
            <span className="flex-1"><span className="block font-semibold">{d.name}</span><span className="block text-xs text-slate-500">Joined {fmtIn(d.firstSeen!, s.now)} · {s.nodes.find((n) => n.id === d.nodeId)!.name}</span></span>
            <span className="text-slate-400">›</span>
          </button>
          <div className="mt-3 text-xs font-semibold text-slate-500">Promote to</div>
          <div className="mt-1"><MoveTo d={d} /></div>
        </Card>
      ))}
    </div>
  )
}

// ---------- sharing ----------
export function ShareWifi() {
  const [show, setShow] = useState(false)
  const { d } = useStore()
  const text = `WIFI:T:WPA;S:${WIFI.ssid};P:${WIFI.pass};;`
  const copy = async () => {
    try { await navigator.clipboard.writeText(WIFI.pass); d({ t: 'toast', msg: 'Password copied' }) } catch { d({ t: 'toast', msg: 'Copy needs HTTPS. Prototype runs on plain HTTP' }) }
  }
  const share = async () => {
    if (navigator.share) { try { await navigator.share({ title: WIFI.ssid, text: `Wi-Fi: ${WIFI.ssid}\nPassword: ${WIFI.pass}` }) } catch { /* cancelled */ } }
    else d({ t: 'toast', msg: 'Share sheet needs HTTPS. Prototype runs on plain HTTP' })
  }
  return (
    <div className="text-center">
      <div className="text-sm text-slate-500">Network</div>
      <div className="text-xl font-bold">{WIFI.ssid}</div>
      <div className="mx-auto mt-4 w-fit rounded-2xl bg-white p-3 shadow-sm"><Qr text={text} className="size-56" /></div>
      <p className="mt-2 text-xs text-slate-500">Point the other phone's camera at the code.</p>
      <button onClick={() => setShow(!show)} className="mt-4 font-mono text-lg">{show ? WIFI.pass : '••••••••••••'} <span className="text-sm text-blue-600">{show ? 'hide' : 'show'}</span></button>
      <div className="mt-4 grid grid-cols-2 gap-2"><Btn onClick={copy}>Copy password</Btn><Btn tone="primary" onClick={share}>Send…</Btn></div>
    </div>
  )
}

export function VisitorsPanel({ open }: { open: (r: SheetRef) => void }) {
  const { s } = useStore()
  const text = `WIFI:T:nopass;S:${VISITOR_WIFI.ssid};;`
  const list = devicesIn(s, 'visitors')
  return (
    <div>
      <div className="print-area rounded-3xl border-2 border-dashed border-slate-300 bg-white p-6 text-center">
        <div className="text-2xl font-bold">Welcome! 👋</div>
        <div className="mt-1 text-sm text-slate-600">Scan to get online</div>
        <div className="mx-auto mt-3 w-fit"><Qr text={text} className="size-48" /></div>
        <div className="mt-2 font-semibold">{VISITOR_WIFI.ssid}</div>
      </div>
      <p className="mt-2 text-xs text-slate-500">Print it and put it on the fridge. Visitors sign themselves in; nobody needs to tap anything. (How sign-in works is still open.)</p>
      <Btn className="mt-3 w-full" onClick={() => window.print()}>🖨 Print</Btn>
      <Section title={`Visitor devices (${list.length})`}>
        <Card className="divide-y divide-slate-100 py-1">{list.length ? list.map((d) => <DeviceRow key={d.id} d={d} onClick={() => open({ k: 'device', id: d.id })} />) : <div className="py-2 text-sm text-slate-500">None right now</div>}</Card>
      </Section>
    </div>
  )
}

// ---------- monitoring ----------
export function MonitorPanel() {
  const { s } = useStore()
  return (
    <div>
      <Card>
        <div className="text-xs font-semibold uppercase text-slate-500">Download, last 24 hours</div>
        <Spark values={s.usage24h} className="h-24" />
        <div className="flex justify-between text-[10px] text-slate-400"><span>21:00 yesterday</span><span>now</span></div>
      </Card>
      <Section title="Time online per group">
        <div className="space-y-2">
          {familyGroups(s).map((g) => (
            <Card key={g.id}>
              <div className="mb-1 flex items-center gap-2 text-sm font-semibold"><span className={cx('size-3 rounded-full', g.color)} />{g.name}<span className="ml-auto text-xs font-normal text-slate-500">today {fmtDur(g.timeOnline[6] * 3600_000)}</span></div>
              <Bars values={g.timeOnline} labels={dayLabels(s.now)} unit="h" color={g.color} max={24} />
            </Card>
          ))}
        </div>
      </Section>
    </div>
  )
}
