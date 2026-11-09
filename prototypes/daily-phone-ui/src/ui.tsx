// PROTOTYPE — shared primitives and the detail sheets every variant can open.
// Variants own their layout and navigation; only the depth-two detail views are shared.
import { useEffect, useState, type ReactNode } from 'react'
import QRCode from 'qrcode'
import { useStore, type State } from './store'
import {
  ICON, ICON_CHOICES, WIFI, DAY, fmtDays, fmtIn, fmtTime, fmtWhen, groupState, linkVerdict, running, upcoming,
  type Device, type Group, type Link, type NetNode, type Schedule,
} from './mock'

export const cx = (...c: (string | false | undefined | null)[]) => c.filter(Boolean).join(' ')

// ---------- derived values ----------
export const activeDevices = (s: State) => s.devices.filter((d) => d.groupId !== 'blackhole' && (d.rate > 0 || d.usage[6] > 0.02))
export const totalRate = (s: State) => Math.round(s.devices.filter((d) => d.groupId !== 'blackhole').reduce((a, d) => a + d.rate, 0) * 10) / 10
export const aps = (s: State) => s.nodes.filter((n) => n.kind === 'ap')
export const devicesIn = (s: State, gid: string) => s.devices.filter((d) => d.groupId === gid)
export const groupById = (s: State, id: string) => s.groups.find((g) => g.id === id)!
export const userGroups = (s: State) => s.groups.filter((g) => g.kind !== 'blackhole' && g.kind !== 'untrusted')
// Untrusted and Visitors are fixed, built-in groups: listed, visitable and pausable like the rest, but never renamed or deleted.
// Untrusted also takes no schedules.
export const familyGroups = (s: State) => s.groups.filter((g) => g.kind !== 'blackhole')
export const schedulableGroups = (s: State) => s.groups.filter((g) => g.kind === 'normal' || g.kind === 'visitors')
export const linkFor = (s: State, nodeId: string) => s.links.find((l) => l.to === nodeId)
export const iconOf = (d: Device) => d.icon ?? ICON[d.type]
/** Everything hanging below a node: its child nodes, recursively. */
const below = (s: State, id: string): string[] => s.nodes.filter((n) => n.parent === id).flatMap((n) => [n.id, ...below(s, n.id)])
/** Mock traffic through a node right now: the devices on it and on everything below it. */
export const nodeRate = (s: State, id: string) => {
  const ids = new Set([id, ...below(s, id)])
  return Math.round(s.devices.filter((d) => ids.has(d.nodeId) && d.groupId !== 'blackhole').reduce((a, d) => a + d.rate, 0) * 10) / 10
}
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
  if (st.kind === 'paused') return { tone: 'red' as const, short: `Paused since ${fmtTime(st.since)}`, long: `Paused since ${fmtTime(st.since)}, until someone resumes` }
  if (st.kind === 'limited') return { tone: 'amber' as const, short: `${st.schedule.name} until ${fmtWhen(st.block.end, s.now)}`, long: `${st.schedule.name}: ${st.schedule.limit.toLowerCase()} off until ${fmtWhen(st.block.end, s.now)}` }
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
      <div className="mb-2 flex h-7 items-center justify-between px-1">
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
  | { k: 'scheduleEdit'; id?: string; groupId?: string }
  | { k: 'newGroup' }
  | { k: 'me' }
  | { k: 'share' } | { k: 'network' } | { k: 'devices'; groupId?: string } | { k: 'untrusted' }

export function Sheet({ title, onClose, children }: { title?: ReactNode; onClose: () => void; children: ReactNode }) {
  useEffect(() => {
    const h = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', h)
    document.body.style.overflow = 'hidden'
    return () => { window.removeEventListener('keydown', h); document.body.style.overflow = '' }
  }, [onClose])
  return (
    <div className="fixed inset-0 z-40 flex items-end justify-center bg-black/40 md:items-center" onClick={onClose}>
      <div onClick={(e) => e.stopPropagation()} className="pb-safe relative flex max-h-[92dvh] w-full flex-col rounded-t-3xl bg-slate-50 md:max-w-lg md:rounded-3xl">
        {title ? (
          <div className="flex items-center justify-between px-5 pt-4 pb-2">
            <h2 className="min-w-0 flex-1 text-lg font-bold">{title}</h2>
            <button onClick={onClose} className="size-9 shrink-0 rounded-full bg-slate-200 text-slate-600">✕</button>
          </div>
        ) : (
          <button onClick={onClose} className="absolute top-4 right-5 z-10 size-9 rounded-full bg-slate-200 text-slate-600">✕</button>
        )}
        <div className={cx('overflow-y-auto px-5 pb-8', !title && 'pt-5')}>{children}</div>
      </div>
    </div>
  )
}

export function SheetHost({ sheet, open, close }: { sheet: SheetRef | null; open: (r: SheetRef) => void; close: () => void }) {
  const { s } = useStore()
  if (!sheet) return null
  switch (sheet.k) {
    case 'device': return <Sheet onClose={close}><DeviceDetail id={sheet.id} /></Sheet>
    case 'group': return <Sheet onClose={close}><GroupDetail id={sheet.id} open={open} /></Sheet>
    case 'schedule': return s.schedules.some((x) => x.id === sheet.id) ? <Sheet title={s.schedules.find((x) => x.id === sheet.id)!.name} onClose={close}><ScheduleDetail id={sheet.id} open={open} /></Sheet> : null
    case 'scheduleEdit': return <Sheet title={sheet.id ? 'Edit schedule' : 'New schedule'} onClose={close}><ScheduleForm id={sheet.id} groupId={sheet.groupId} done={(id) => (id ? open({ k: 'schedule', id }) : close())} /></Sheet>
    case 'me': return <Sheet title="You" onClose={close}><MePanel /></Sheet>
    case 'newGroup': return <Sheet title="New group" onClose={close}><NewGroupForm done={close} /></Sheet>
    case 'node': return <Sheet title={s.nodes.find((n) => n.id === sheet.id)!.name} onClose={close}><NodeDetail id={sheet.id} open={open} /></Sheet>
    case 'share': return <Sheet title="Share Wi-Fi" onClose={close}><ShareWifi /></Sheet>
    case 'network': return <Sheet title="Network" onClose={close}><NetworkPanel open={open} /></Sheet>
    case 'devices': return <Sheet title="Devices" onClose={close}><DevicesPanel open={open} groupId={sheet.groupId} /></Sheet>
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
      <Icon value={iconOf(d)} className="text-2xl" size="size-8" />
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
  const targets = s.groups.filter((g) => g.id !== d.groupId && (g.kind !== 'blackhole' || s.role === 'owner'))
  return (
    <div className="flex flex-wrap gap-2">
      {targets.map((g) => (
        <button key={g.id} onClick={() => dispatch({ t: 'move', deviceId: d.id, groupId: g.id })}
          className={cx('flex min-h-11 items-center gap-2 rounded-xl px-3 text-sm font-medium', g.kind === 'blackhole' ? 'bg-slate-900 text-white' : 'bg-white shadow-sm active:bg-slate-100')}>
          <Icon value={g.icon} className="text-base leading-none" size="size-5" />{g.name}
        </button>
      ))}
    </div>
  )
}

// Device page: layout 1 of three was chosen (round 5); the other two are in the branch history.
function seed(id: string) { let h = 0; for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0; return h }
/** Mock series for one device, shaped like the household's traffic and scaled to the device. */
export function deviceSeries(s: State, d: Device, range: 'live' | '24h' | '7d' | '30d') {
  const k = seed(d.id)
  const scale = Math.max(0.05, d.usage.reduce((a, b) => a + b, 0) / 7) / 4
  if (range === 'live') return Array.from({ length: 60 }, (_, i) => Math.max(0, d.rate * (0.6 + 0.8 * Math.abs(Math.sin((s.now / 5000 + i) * 0.7 + k)))))
  if (range === '24h') return s.usage24h.map((v, i) => Math.round(v * scale * (0.5 + Math.abs(Math.sin(i * 0.9 + k))) * 10) / 10)
  if (range === '7d') return d.usage
  return Array.from({ length: 30 }, (_, i) => Math.round(d.usage[i % 7] * (0.7 + 0.6 * Math.abs(Math.sin(i + k))) * 100) / 100)
}

/** An icon: an emoji, or a photo the person took (stored as a small data URL). */
export function Icon({ value, className = 'text-5xl', size = 'size-14' }: { value: string; className?: string; size?: string }) {
  if (value.startsWith('data:')) return <img src={value} alt="" className={cx(size, 'rounded-2xl object-cover')} />
  return <span className={className}>{value}</span>
}

/** Shrink a camera photo to a square thumbnail so it fits in memory and in a backup. */
function toThumb(file: File): Promise<string> {
  return new Promise((ok, fail) => {
    const img = new Image()
    img.onload = () => {
      const n = 160
      const c = document.createElement('canvas')
      c.width = c.height = n
      const side = Math.min(img.width, img.height)
      c.getContext('2d')!.drawImage(img, (img.width - side) / 2, (img.height - side) / 2, side, side, 0, 0, n, n)
      URL.revokeObjectURL(img.src)
      ok(c.toDataURL('image/jpeg', 0.8))
    }
    img.onerror = fail
    img.src = URL.createObjectURL(file)
  })
}

function IconPicker({ current, pick }: { current: string; pick: (icon: string) => void }) {
  const photo = async (e: React.ChangeEvent<HTMLInputElement>) => { const f = e.target.files?.[0]; if (f) pick(await toThumb(f)) }
  const btn = 'flex min-h-11 cursor-pointer items-center justify-center gap-2 rounded-xl bg-slate-100 text-sm font-semibold active:bg-slate-200'
  return (
    <Card className="mt-3">
      <div className="grid grid-cols-2 gap-2">
        <label className={btn}>📷 Take photo<input type="file" accept="image/*" capture="environment" className="hidden" onChange={photo} /></label>
        <label className={btn}>🖼 Choose photo<input type="file" accept="image/*" className="hidden" onChange={photo} /></label>
      </div>
      <div className="mt-3 grid grid-cols-6 gap-1">
        {ICON_CHOICES.map((i) => <button key={i} onClick={() => pick(i)} className={cx('rounded-xl py-1.5 text-3xl', current === i && 'bg-blue-100')}>{i}</button>)}
      </div>
    </Card>
  )
}

/** The one header devices and groups share: icon and name in the same places, a pen on each, room for an action. */
function EntityHeader({ icon, setIcon, name, setName, canRename = true, tag, sub, action }: {
  icon: string; setIcon: (i: string) => void; name: string; setName: (n: string) => void; canRename?: boolean; tag?: ReactNode; sub?: ReactNode; action?: ReactNode
}) {
  const [picking, setPicking] = useState(false)
  const [naming, setNaming] = useState(false)
  return (
    <div className="pr-11">
      <div className="flex items-center gap-3">
        <button onClick={() => setPicking(!picking)} className="relative shrink-0">
          <Icon value={icon} /><span className="absolute -right-1 -bottom-1 rounded-full bg-white px-1 text-xs text-blue-600 shadow">✎</span>
        </button>
        <div className="min-w-0 flex-1">
          {naming ? (
            <input autoFocus value={name} onChange={(e) => setName(e.target.value)} onBlur={() => setNaming(false)} onKeyDown={(e) => e.key === 'Enter' && setNaming(false)}
              className="w-full rounded-lg border border-slate-300 px-2 py-0.5 text-lg font-semibold" />
          ) : canRename ? (
            <button onClick={() => setNaming(true)} className="max-w-full truncate text-left text-lg font-semibold">{name} <span className="text-sm text-blue-600">✎</span></button>
          ) : (
            <div className="truncate text-lg font-semibold">{name} {tag}</div>
          )}
          {sub}
        </div>
        {action}
      </div>
      {picking && <IconPicker current={icon} pick={(i) => { setIcon(i); setPicking(false) }} />}
    </div>
  )
}

function DeviceHeader({ d }: { d: Device }) {
  const { s, d: dispatch } = useStore()
  const g = groupById(s, d.groupId)
  return (
    <EntityHeader icon={iconOf(d)} setIcon={(icon) => dispatch({ t: 'setIcon', deviceId: d.id, icon })} name={d.name} setName={(name) => dispatch({ t: 'renameDevice', deviceId: d.id, name })}
      sub={<>
        <div className="flex items-center gap-2 text-sm text-slate-600"><Icon value={g.icon} className="text-base leading-none" size="size-5" />{g.name}</div>
        {d.thisDevice && <div className="text-xs font-semibold text-blue-700">This is the phone you're holding</div>}
        {d.firstSeen && <div className="text-xs text-slate-500">First seen {fmtIn(d.firstSeen, s.now)}</div>}
      </>} />
  )
}

function GroupHeader({ g }: { g: Group }) {
  const { s, d } = useStore()
  const builtIn = g.kind === 'untrusted' || g.kind === 'visitors'
  const n = devicesIn(s, g.id).length
  return (
    <EntityHeader icon={g.icon} setIcon={(icon) => d({ t: 'setGroupIcon', groupId: g.id, icon })} name={g.name} setName={(name) => d({ t: 'rename', groupId: g.id, name })}
      canRename={!builtIn} tag={<span className="rounded bg-slate-200 px-1.5 align-middle text-[11px] font-semibold text-slate-600">built-in</span>}
      sub={<div className="text-sm text-slate-600">{n} device{n === 1 ? '' : 's'}</div>}
      action={<PauseButton g={g} />} />
  )
}

function DeviceNotice({ d }: { d: Device }) {
  const { s } = useStore()
  const g = groupById(s, d.groupId)
  if (g.kind === 'untrusted') return (
    <Card className="mt-4 border border-amber-200 bg-amber-50">
      <div className="text-sm">The appliance doesn't recognise this device. It has slow internet and can't reach anything at home while you decide.</div>
      <div className="mt-3 text-xs font-semibold text-slate-500">Promote to</div>
      <div className="mt-1"><MoveTo d={d} /></div>
    </Card>
  )
  if (g.kind === 'blackhole') return <Card className="mt-4 bg-slate-900 text-white"><div className="text-sm">Looks online to itself. Every packet is logged and dropped.</div></Card>
  return null
}

function DeviceFacts({ d }: { d: Device }) {
  const { s } = useStore()
  const node = s.nodes.find((n) => n.id === d.nodeId)!
  return (
    <Card className="divide-y divide-slate-100 py-1 text-sm">
      {[
        ['Type', d.type],
        ['Connected to', d.port ? `${node.name}, port ${d.port}` : node.name],
        ['Band', d.band],
        ['Link quality', d.signal],
        ['Right now', d.rate ? `${d.rate} Mbps` : 'Idle'],
        ['MAC', d.mac],
      ].map(([k, v]) => (
        <div key={k} className="flex justify-between py-2"><span className="text-slate-500">{k}</span><span className="font-medium">{v}</span></div>
      ))}
    </Card>
  )
}

function Lookups({ d }: { d: Device }) {
  if (!d.lookups) return null
  return <Section title="Recent lookups"><Card className="space-y-1 font-mono text-xs">{d.lookups.map((l) => <div key={l}>{l}</div>)}</Card></Section>
}

/** Moving a device is rare, so it sits behind a row instead of a row of buttons. */
function GroupRow({ d }: { d: Device }) {
  const { s } = useStore()
  const g = groupById(s, d.groupId)
  const [open, setOpen] = useState(false)
  if (g.kind === 'untrusted') return null
  return (
    <Card className="py-2">
      <button onClick={() => setOpen(!open)} className="flex w-full items-center justify-between py-1 text-sm">
        <span className="text-slate-500">Group</span>
        <span className="flex items-center gap-2 font-medium"><Icon value={g.icon} className="text-base leading-none" size="size-5" />{g.name}<span className="text-blue-600">{open ? 'Cancel' : 'Change'}</span></span>
      </button>
      {open && <div className="mt-2 border-t border-slate-100 pt-3"><MoveTo d={d} /></div>}
    </Card>
  )
}

function UsageGraphs({ d }: { d: Device }) {
  const { s } = useStore()
  return (
    <>
      <Section title="Network use, last 24 hours"><Card><Spark values={deviceSeries(s, d, '24h')} /><div className="flex justify-between text-[10px] text-slate-400"><span>21:00 yesterday</span><span>now</span></div></Card></Section>
      <Section title="Data, last 7 days"><Card><Bars values={d.usage} labels={dayLabels(s.now)} /><div className="mt-1 text-right text-[10px] text-slate-400">GB per day</div></Card></Section>
    </>
  )
}

// Everything on one scrolling page, moving tucked in at the bottom
function DeviceSummary({ d }: { d: Device }) {
  return (
    <div>
      <DeviceHeader d={d} />
      <DeviceNotice d={d} />
      <UsageGraphs d={d} />
      <Lookups d={d} />
      <Section title="Details"><DeviceFacts d={d} /></Section>
      <div className="mt-6"><GroupRow d={d} /></div>
    </div>
  )
}

function DeviceDetail({ id }: { id: string }) {
  const { s } = useStore()
  const d = s.devices.find((x) => x.id === id)!
  return <DeviceSummary d={d} />
}

// ---------- groups and schedules ----------
// The button names its action and stays neutral; the status dot and text next to it show the state.
// Red is kept for destructive actions, and pausing is easy to undo (see the ticket for sources).
export function PauseButton({ g }: { g: Group }) {
  const { d } = useStore()
  return (
    <button onClick={(e) => { e.stopPropagation(); d({ t: g.paused ? 'resume' : 'pause', groupId: g.id }) }}
      className="min-h-10 w-28 shrink-0 rounded-full border border-slate-300 bg-white px-3 text-sm font-semibold text-slate-800 active:bg-slate-100">
      {g.paused ? '▶ Resume' : '⏸ Pause'}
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

function ScheduleDetail({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s, d } = useStore()
  const sc = s.schedules.find((x) => x.id === id)!
  const ov = s.overrides.filter((o) => o.scheduleId === id)
  return (
    <div className={cx(!sc.active && 'opacity-80')}>
      <div className="text-3xl font-bold tabular-nums">{sc.start}–{sc.end}</div>
      <div className="text-sm text-slate-600">{fmtDays(sc.days)} · {sc.limit} off</div>
      <div className="mt-2 flex flex-wrap gap-1.5">
        {sc.groupIds.map((gid) => { const g = groupById(s, gid); return <span key={gid} className="flex items-center gap-1.5 rounded-full bg-white px-2.5 py-1 text-xs shadow-sm"><Icon value={g.icon} className="text-base leading-none" size="size-5" />{g.name}</span> })}
      </div>
      <Card className="mt-4"><div className="font-medium">{scheduleLine(s, sc)}</div>
        {ov.length > 0 && <ul className="mt-1 list-disc pl-5 text-sm text-slate-600">{ov.map((o, i) => <li key={i}>{o.kind === 'skip' ? 'Next block skipped' : o.kind === 'end' ? `Ended early at ${fmtTime(o.at)}` : `Starts at ${fmtTime(o.newStart)} instead`}</li>)}</ul>}
      </Card>
      <div className="mt-4"><ScheduleActions sc={sc} /></div>
      <p className="mt-4 text-xs text-slate-500">Skip, delay and end undo themselves and never edit the schedule. They affect every group the schedule covers.</p>
      <div className="mt-6 grid grid-cols-2 gap-2">
        <Btn onClick={() => open({ k: 'scheduleEdit', id })}>✎ Edit schedule</Btn>
        <Btn tone="ghost" className="text-red-600" onClick={() => d({ t: 'deleteSchedule', scheduleId: id })}>Delete</Btn>
      </div>
    </div>
  )
}

const LIMITS = ['All internet', 'Social media and games', 'Games', 'Social media', 'Video streaming']
const DAY_LETTERS = ['S', 'M', 'T', 'W', 'T', 'F', 'S']

/** Create or edit a schedule. Owners and managers both get this. */
function ScheduleForm({ id, groupId, done }: { id?: string; groupId?: string; done: (id?: string) => void }) {
  const { s, d } = useStore()
  const cur = id ? s.schedules.find((x) => x.id === id)! : undefined
  const [f, setF] = useState<Schedule>(cur ?? { id: `s${Date.now()}`, name: '', groupIds: groupId ? [groupId] : [], days: [0, 1, 2, 3, 4], start: '21:00', end: '07:00', limit: 'All internet', active: true })
  const set = (p: Partial<Schedule>) => setF({ ...f, ...p })
  const toggle = <T,>(xs: T[], x: T) => (xs.includes(x) ? xs.filter((y) => y !== x) : [...xs, x])
  const ok = f.name.trim() && f.groupIds.length && f.days.length
  const input = 'mt-1 block w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-base text-slate-900'
  return (
    <div className="space-y-4">
      <label className="block text-sm text-slate-500">Name<input value={f.name} placeholder="Bedtime" onChange={(e) => set({ name: e.target.value })} className={input} /></label>
      <div>
        <div className="text-sm text-slate-500">Groups</div>
        <div className="mt-1 flex flex-wrap gap-2">
          {schedulableGroups(s).map((g) => (
            <button key={g.id} onClick={() => set({ groupIds: toggle(f.groupIds, g.id) })}
              className={cx('flex min-h-10 items-center gap-2 rounded-full px-3 text-sm font-medium', f.groupIds.includes(g.id) ? 'bg-blue-600 text-white' : 'bg-white shadow-sm')}>
              <Icon value={g.icon} className="text-base leading-none" size="size-5" />{g.name}
            </button>
          ))}
        </div>
      </div>
      <div>
        <div className="text-sm text-slate-500">Days</div>
        <div className="mt-1 grid grid-cols-7 gap-1">
          {[1, 2, 3, 4, 5, 6, 0].map((n) => (
            <button key={n} onClick={() => set({ days: toggle(f.days, n) })} className={cx('aspect-square rounded-full text-sm font-semibold', f.days.includes(n) ? 'bg-blue-600 text-white' : 'bg-white shadow-sm')}>{DAY_LETTERS[n]}</button>
          ))}
        </div>
      </div>
      <div className="grid grid-cols-2 gap-3">
        <label className="block text-sm text-slate-500">Off from<input type="time" value={f.start} onChange={(e) => set({ start: e.target.value })} className={input} /></label>
        <label className="block text-sm text-slate-500">Back on<input type="time" value={f.end} onChange={(e) => set({ end: e.target.value })} className={input} /></label>
      </div>
      <label className="block text-sm text-slate-500">What goes off
        <select value={f.limit} onChange={(e) => set({ limit: e.target.value })} className={input}>{LIMITS.map((l) => <option key={l}>{l}</option>)}</select>
      </label>
      <div className="grid grid-cols-2 gap-2 pt-2">
        <Btn onClick={() => done(id)}>Cancel</Btn>
        <Btn tone="primary" disabled={!ok} onClick={() => { d({ t: 'saveSchedule', schedule: { ...f, name: f.name.trim() } }); done(f.id) }}>{cur ? 'Save' : 'Create'}</Btn>
      </div>
    </div>
  )
}

/** Owner only: a new access group. Its rules (reach, filtering, speed) are setup and still fog. */
function NewGroupForm({ done }: { done: () => void }) {
  const { d } = useStore()
  const [name, setName] = useState('')
  return (
    <div className="space-y-4">
      <label className="block text-sm text-slate-500">Name<input value={name} placeholder="Grandparents" onChange={(e) => setName(e.target.value)} className="mt-1 block w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-base text-slate-900" /></label>
      <p className="text-xs text-slate-500">What the group may reach, its filtering and its speed are setup, which isn't prototyped yet.</p>
      <div className="grid grid-cols-2 gap-2"><Btn onClick={done}>Cancel</Btn><Btn tone="primary" disabled={!name.trim()} onClick={() => { d({ t: 'addGroup', name: name.trim() }); done() }}>Create</Btn></div>
    </div>
  )
}

function GroupDetail({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s, d } = useStore()
  const g = groupById(s, id)
  const scheds = s.schedules.filter((x) => x.groupIds.includes(id))
  const [adding, setAdding] = useState(false)
  // Only devices nobody has sorted yet; a device in another custom group is moved from its own page.
  const addable = s.devices.filter((x) => x.groupId !== id && (groupById(s, x.groupId).kind === 'untrusted' || groupById(s, x.groupId).kind === 'visitors'))
  return (
    <div>
      <GroupHeader g={g} />
      {g.kind === 'visitors' && (
        <Card className="mt-4 border border-pink-200 bg-pink-50 text-sm">For guests' devices: good internet, cut off from everything at home. Its rules are fixed.</Card>
      )}
      {g.kind === 'untrusted' && (
        <Card className="mt-4 border border-amber-200 bg-amber-50 text-sm">Where unknown devices land. Slow internet, can't reach anything at home, lookups logged. Its rules are fixed, and it takes no schedules.</Card>
      )}
      {scheds.length > 0 && (
        <Section title="Schedules">
          {/* Read-only here: a schedule can cover several groups, so it is changed from its own page. */}
          <Card className="divide-y divide-slate-100 py-0.5">
            {scheds.map((sc) => {
              const run = sc.active && running(sc, s.overrides, s.now)
              return (
                <button key={sc.id} onClick={() => open({ k: 'schedule', id: sc.id })} className={cx('flex w-full items-center gap-2 py-2 text-left text-sm', !sc.active && 'opacity-50')}>
                  <Dot tone={!sc.active ? 'grey' : run ? 'amber' : 'green'} />
                  <span className="min-w-0 flex-1 truncate font-medium">{sc.name}</span>
                  <span className="text-xs tabular-nums text-slate-500">{sc.start}–{sc.end}</span>
                  <span className="text-slate-300">›</span>
                </button>
              )
            })}
          </Card>
        </Section>
      )}
      <Section title={`Devices (${devicesIn(s, id).length})`} action={<button className="text-sm font-semibold text-blue-600" onClick={() => setAdding(!adding)}>{adding ? 'Done' : '+ Add'}</button>}>
        {adding && (
          <Card className="mb-2 space-y-3">
            <div className="text-sm text-slate-500">New and visitor devices. Devices in other groups are moved from their own page.</div>
            {addable.length === 0 && <div className="text-sm text-slate-400">Nothing waiting.</div>}
            {addable.map((x) => (
              <button key={x.id} onClick={() => d({ t: 'move', deviceId: x.id, groupId: id })} className="flex w-full items-center gap-2 text-left text-sm">
                <span className="size-5 rounded border border-slate-300" /><Icon value={iconOf(x)} className="text-base" size="size-5" /> {x.name}<span className="text-slate-400">· {groupById(s, x.groupId).name}</span>
              </button>
            ))}
          </Card>
        )}
        <Card className="divide-y divide-slate-100 py-1">{devicesIn(s, id).map((x) => <DeviceRow key={x.id} d={x} onClick={() => open({ k: 'device', id: x.id })} />)}</Card>
      </Section>
      <Section title="Time online"><Card><Bars values={g.timeOnline} labels={dayLabels(s.now)} unit="h" color={g.color} max={24} /></Card></Section>
      <p className="mt-4 text-xs text-slate-400">Filtering: {g.filtering} <span className="rounded bg-fuchsia-100 px-1 font-semibold text-fuchsia-700">mock-up only, not decided</span></p>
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
  const [view, setView] = useState<'list' | 'map'>('list')
  return (
    <div>
      <InternetCard />
      <div className="mt-6 grid grid-cols-2 rounded-xl bg-slate-200 p-1 text-sm font-semibold">
        {(['list', 'map'] as const).map((v) => <button key={v} onClick={() => setView(v)} className={cx('rounded-lg py-2', view === v && 'bg-white shadow-sm')}>{v === 'list' ? 'List' : 'Map'}</button>)}
      </div>
      {view === 'map' ? (
        <Section title="Network map" action={<button className="text-sm font-semibold text-blue-600" onClick={() => d({ t: 'test', linkIds: s.links.map((l) => l.id) })}>Test all</button>}>
          <Card className="px-2">
            <div className="overflow-x-auto pb-1"><div className="mx-auto w-fit"><TreeNode id="internet" open={open} /></div></div>
            <div className="mt-2 flex justify-center gap-4 text-[11px] text-slate-500"><span>Tap a box for details</span><span>Tap a line to test it</span></div>
          </Card>
        </Section>
      ) : (
        <>
          <Section title="Router, switches and access points">
            <Card className="divide-y divide-slate-100 py-1">
              {s.nodes.filter((n) => n.kind !== 'internet').map((n) => (
                <button key={n.id} onClick={() => open({ k: 'node', id: n.id })} className="flex w-full items-center gap-3 py-2.5 text-left">
                  <span className="text-xl">{ICON[n.kind]}</span>
                  <span className="min-w-0 flex-1"><span className="block text-sm font-medium">{n.name}</span><span className="block text-xs text-slate-500">{n.location} · {s.devices.filter((x) => x.nodeId === n.id).length} devices</span></span>
                  <span className="text-right text-xs tabular-nums text-slate-600">{n.online ? `${nodeRate(s, n.id)} Mbps` : ''}</span>
                  <Dot tone={n.online ? 'green' : 'red'} />
                </button>
              ))}
            </Card>
          </Section>
          <Section title="Every link" action={<button className="text-sm font-semibold text-blue-600" onClick={() => d({ t: 'test', linkIds: s.links.map((l) => l.id) })}>Test all</button>}>
            <Card className="divide-y divide-slate-100 py-1">{s.links.map((l) => <LinkRow key={l.id} l={l} />)}</Card>
          </Section>
        </>
      )}
    </div>
  )
}

export function TreeNode({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s } = useStore()
  const n = s.nodes.find((x) => x.id === id)!
  const kids = s.nodes.filter((x) => x.parent === id)
  const devs = s.devices.filter((x) => x.nodeId === id).length
  return (
    <div className="flex flex-col items-center">
      <button onClick={() => n.kind !== 'internet' && open({ k: 'node', id })}
        className={cx('flex w-[5.5rem] flex-col items-center rounded-2xl border px-1 py-1.5', n.online ? 'border-slate-200 bg-slate-50' : 'border-red-300 bg-red-50')}>
        <span className="text-xl leading-none">{ICON[n.kind]}</span>
        <span className="mt-0.5 line-clamp-2 text-center text-[11px] font-semibold leading-tight">{n.name}</span>
        <span className="mt-0.5 flex items-center gap-1 text-[10px] text-slate-500"><Dot tone={n.online ? 'green' : 'red'} />{n.online ? (devs ? `${devs} dev` : 'OK') : 'Offline'}</span>
      </button>
      {kids.length > 0 && (
        <>
          <div className="h-2 w-0.5 bg-slate-300" />
          <div className="flex">
            {kids.map((c, i) => (
              <div key={c.id} className="relative flex flex-col items-center px-0.5">
                {kids.length > 1 && <div className={cx('absolute top-0 h-0.5 bg-slate-300', i === 0 ? 'left-1/2 right-0' : i === kids.length - 1 ? 'left-0 right-1/2' : 'inset-x-0')} />}
                <Edge nodeId={c.id} />
                <TreeNode id={c.id} open={open} />
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  )
}

function Edge({ nodeId }: { nodeId: string }) {
  const { s, d } = useStore()
  const l = linkFor(s, nodeId)!
  const v = linkVerdict(l, s.nodes)
  const busy = s.testing.includes(l.id)
  const line = { green: 'bg-emerald-400', amber: 'bg-amber-400', red: 'bg-red-400', grey: 'bg-slate-300' }[verdictTone(v)]
  return (
    <button onClick={() => d({ t: 'test', linkIds: [l.id] })} className="flex h-12 flex-col items-center">
      <span className={cx('w-1 flex-1 rounded', line, busy && 'animate-pulse')} />
      <span className={cx('rounded-full px-1.5 text-[10px] font-semibold tabular-nums', v === 'slow' ? 'bg-amber-100 text-amber-800' : v === 'down' ? 'bg-red-100 text-red-700' : 'text-slate-500')}>
        {busy ? '…' : v === 'down' ? '✕' : l.last ? `${l.last.down}${v === 'slow' ? ' ⚠' : ''}` : '?'}
      </span>
      <span className={cx('w-1 flex-1 rounded', line, busy && 'animate-pulse')} />
    </button>
  )
}

/** What sits on each port of a switch or the router: the uplink, child nodes and wired devices. */
function portsOf(s: State, n: NetNode) {
  const rows: { port: number; label: string; icon: string; speed: string; rate: number | null; open?: SheetRef }[] = []
  if (n.ports) {
    rows.push({ port: 1, label: n.kind === 'router' ? 'Internet (WAN)' : `Uplink to ${s.nodes.find((x) => x.id === n.parent)?.name}`, icon: '⬆️', speed: n.speed ?? '1 Gbps', rate: nodeRate(s, n.id) })
    for (const c of s.nodes.filter((x) => x.parent === n.id)) rows.push({ port: c.port!, label: c.name, icon: ICON[c.kind], speed: c.online ? c.speed ?? '1 Gbps' : 'No link', rate: c.online ? nodeRate(s, c.id) : null, open: { k: 'node', id: c.id } })
    for (const d of s.devices.filter((x) => x.nodeId === n.id && x.port)) rows.push({ port: d.port!, label: d.name, icon: iconOf(d), speed: '1 Gbps', rate: d.rate, open: { k: 'device', id: d.id } })
    for (let p = 1; p <= n.ports; p++) if (!rows.some((r) => r.port === p)) rows.push({ port: p, label: 'Empty', icon: '·', speed: '', rate: null })
  }
  return rows.sort((a, b) => a.port - b.port)
}

function NodeDetail({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s } = useStore()
  const n = s.nodes.find((x) => x.id === id)!
  const l = linkFor(s, id)
  const devs = s.devices.filter((x) => x.nodeId === id)
  const share = nodeRate(s, id) / Math.max(1, totalRate(s))
  const series = s.usage24h.map((v) => Math.round(v * share))
  const ports = portsOf(s, n)
  return (
    <div>
      <div className="flex items-center gap-2"><Dot tone={n.online ? 'green' : 'red'} /><span>{n.online ? `Online · ${nodeRate(s, id)} Mbps right now` : `Offline since ${fmtWhen(n.offlineSince ?? s.now, s.now)}`}</span></div>
      <div className="text-sm text-slate-500">{n.location}</div>
      {n.online && <Section title="Traffic, last 24 hours"><Card><Spark values={series} /><div className="flex justify-between text-[10px] text-slate-400"><span>21:00 yesterday</span><span>now</span></div></Card></Section>}
      {l && <Section title="Link to it"><Card className="py-1"><LinkRow l={l} /></Card></Section>}
      {ports.length > 0 && (
        <Section title={`Ports (${n.ports})`}>
          <Card className="divide-y divide-slate-100 py-1">
            {ports.map((p) => (
              <button key={p.port} disabled={!p.open} onClick={() => p.open && open(p.open)} className={cx('flex w-full items-center gap-3 py-2 text-left', !p.open && 'opacity-60')}>
                <span className="w-6 text-center text-xs font-bold text-slate-400">{p.port}</span>
                <Icon value={p.icon} className="text-lg" size="size-6" />
                <span className="min-w-0 flex-1"><span className="block truncate text-sm font-medium">{p.label}</span>{p.speed && <span className={cx('block text-xs', p.speed === '100 Mbps' ? 'font-semibold text-amber-700' : 'text-slate-500')}>{p.speed}{p.speed === '100 Mbps' && ' · slower than expected'}</span>}</span>
                <span className="text-right text-xs tabular-nums text-slate-600">{p.rate === null ? '' : `${p.rate} Mbps`}</span>
              </button>
            ))}
          </Card>
        </Section>
      )}
      {devs.length > 0 && n.kind === 'ap' && <Section title={`Connected devices (${devs.length})`}><Card className="divide-y divide-slate-100 py-1">{devs.map((x) => <DeviceRow key={x.id} d={x} showGroup onClick={() => open({ k: 'device', id: x.id })} />)}</Card></Section>}
      <p className="mt-4 text-xs text-slate-500">Mock data. Whether switches and access points can report this is the research ticket on their status.</p>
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
            <Icon value={iconOf(d)} className="text-3xl" size="size-10" />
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
// One network and one code for everyone. A new device lands in Untrusted and someone promotes it.
export function ShareWifi() {
  const [show, setShow] = useState(false)
  const { d } = useStore()
  const text = `WIFI:T:WPA;S:${WIFI.ssid};P:${WIFI.pass};;`
  const copy = async () => {
    try { await navigator.clipboard.writeText(WIFI.pass); d({ t: 'toast', msg: 'Password copied' }) } catch { d({ t: 'toast', msg: 'Copy needs HTTPS. Prototype runs on plain HTTP' }) }
  }
  return (
    <div className="text-center">
      <div className="print-area rounded-3xl border-2 border-dashed border-slate-300 bg-white p-6">
        <div className="text-sm text-slate-500">Wi-Fi</div>
        <div className="text-2xl font-bold">{WIFI.ssid}</div>
        <div className="mx-auto mt-3 w-fit"><Qr text={text} className="size-56" /></div>
        <div className="mt-1 text-sm text-slate-600">Point your camera at the code</div>
      </div>
      <button onClick={() => setShow(!show)} className="mt-4 font-mono text-lg">{show ? WIFI.pass : '••••••••••••'} <span className="text-sm text-blue-600">{show ? 'hide' : 'show'}</span></button>
      <div className="mt-4 grid grid-cols-2 gap-2"><Btn onClick={copy}>Copy password</Btn><Btn onClick={() => window.print()}>🖨 Print card</Btn></div>
      <p className="mt-3 text-xs text-slate-500">Print it for the fridge. Family and visitors use the same code; new devices show up under "New devices to look at" until someone puts them in a group.</p>
    </div>
  )
}


// ---------- you ----------
// Same entry point for every role; only what's inside differs.
export function MePanel() {
  const { s } = useStore()
  return (
    <div className="space-y-3">
      <Card><div className="text-sm text-slate-500">Signed in as</div><div className="font-semibold capitalize">{s.role}</div></Card>
      <Card className="divide-y divide-slate-100 py-1 text-sm">
        <div className="py-2.5">Your passkeys and phones <span className="text-xs text-slate-400">(not prototyped)</span></div>
        {s.role === 'owner' && <div className="py-2.5">⚙️ Setup: interfaces, groups' rules, people <span className="text-xs text-slate-400">(fog)</span></div>}
        <div className="py-2.5 text-red-600">Sign out</div>
      </Card>
    </div>
  )
}
