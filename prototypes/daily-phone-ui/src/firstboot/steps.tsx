// PROTOTYPE — the pages of the first-boot wizard: the doorway, the check page (internet and firmware), the admin password,
// the Wi-Fi, the scan of the LAN with adoption, the known devices, and Activate. The wizard's own buttons live in
// variants.tsx; these pages only hold content and row actions.
import { useState, type ReactNode } from 'react'
import { Btn, Qr, Sheet, cx } from '../ui'
import { ICON } from '../mock'
import { suggestPassword, suggestWifiName, unitName, type Found, type Known, type Scenario, type Via } from './world'

export type Wan = 'on' | 'dead' | 'none' // works · cable in but no internet · no cable
export type FwWorld = 'current' | 'new' | 'security'
export type Fw = 'hidden' | 'checking' | 'current' | 'available' | 'declined' | 'downloading' | 'installing' | 'restarting' | 'updated'
export type Scan = 'ask' | 'skipped' | 'scanning' | 'done'
export const FW_NOW = '0.9.0'
export const FW_NEW = '0.9.1'
const NOTES = `https://github.com/aquamoth/wrenway/releases/tag/v${FW_NEW}`

export interface Ctx {
  sc: Scenario
  via: Via
  wide: boolean // laptop-width screen
  wan: Wan
  online: boolean
  checking: boolean
  fw: Fw
  fwKind: FwWorld
  fwProgress: number // 0..1 while downloading
  update: () => void
  declineUpdate: () => void
  password: string | null
  savePassword: (p: string) => void
  hasWifi: boolean // the box has radios, or there are access points to put the Wi-Fi on
  wifi: { ssid: string; pass: string } | null
  saveWifi: (w: { ssid: string; pass: string } | null) => void
  known: Known[]
  editKnown: (id: string, patch: Partial<Known>) => void
  scan: Scan
  startScan: () => void
  skipScan: () => void
  found: Found[] // revealed by the scan so far
  adoption: Record<string, 'adopting' | 'adopted'>
  adopt: (id: string) => void
  canActivate: boolean
  activate: () => void
}

export const GROUPS = [
  { id: 'default', name: 'Default', icon: '🔑' },
  { id: 'visitors', name: 'Visitors', icon: '🧳' },
  { id: 'untrusted', name: 'Untrusted', icon: '❔' },
  { id: 'blackhole', name: 'Black hole', icon: '🕳️' },
] as const

/** The plain-HTTP page the captive portal shows. It warns about the certificate, then moves to https://router.local. */
export function Doorway({ start }: { start: () => void }) {
  return (
    <div className="flex flex-1 flex-col items-center justify-center px-6 py-10 text-center">
      <div className="text-6xl">{ICON.router}</div>
      <h1 className="mt-4 text-2xl font-bold">Set up your router</h1>
      <p className="mt-3 max-w-xs text-slate-600">On the next page your browser warns that the router's certificate isn't trusted. Accept it to continue.</p>
      <Btn tone="primary" className="mt-8 min-h-14 w-full max-w-xs text-base" onClick={start}>Continue</Btn>
    </div>
  )
}

/** The first HTTPS page: is there internet, and is there newer firmware? */
export function CheckStep({ ctx }: { ctx: Ctx }) {
  const fwDone = ctx.fw === 'current' || ctx.fw === 'declined' || ctx.fw === 'updated'
  return (
    <div className="divide-y divide-slate-100">
      <div className="py-3">
        <Row icon={ICON.internet} name="Internet" right={
          <Pill tone={ctx.online ? 'green' : ctx.checking ? 'grey' : 'amber'}>{ctx.online ? 'Connected' : ctx.checking ? 'Checking…' : 'Not connected'}</Pill>
        } />
        {!ctx.online && !ctx.checking && (
          <div className="mt-3 rounded-2xl bg-blue-50 p-4 text-center">
            <div className="font-semibold text-blue-900">{ctx.wan === 'none' ? 'Plug the internet cable into a free port' : 'The internet cable is in, but no internet comes through'}</div>
            <div className="mt-4"><Ports ctx={ctx} /></div>
          </div>
        )}
      </div>
      {ctx.fw !== 'hidden' && (
        <div className="py-3">
          <Row icon="⬆️" name="Firmware" right={
            ctx.fw === 'checking' ? <Pill tone="grey">Checking…</Pill>
              : ctx.fw === 'updated' ? <Pill tone="green">{FW_NEW}</Pill>
              : ctx.fw === 'current' ? <Pill tone="green">{FW_NOW}</Pill>
              : ctx.fw === 'downloading' ? <Pill tone="blue">Downloading</Pill>
              : ctx.fw === 'installing' ? <Pill tone="blue">Installing</Pill>
              : <Pill tone="grey">{FW_NOW}</Pill>
          } />
          {!fwDone && ctx.fw !== 'checking' && (
            <div className="mt-2 ml-11 rounded-2xl bg-white p-3 ring-1 ring-slate-200">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-semibold">{FW_NEW} is available</span>
                {ctx.fwKind === 'security' && <Pill tone="red">Security fix</Pill>}
              </div>
              <a href={NOTES} target="_blank" rel="noreferrer" className="mt-1 inline-block text-sm font-semibold text-blue-600">Release notes ↗</a>
              {ctx.fw === 'downloading' && (
                <div className="mt-3 h-2 overflow-hidden rounded-full bg-slate-100"><div className="h-full bg-blue-600 transition-all" style={{ width: `${Math.round(ctx.fwProgress * 100)}%` }} /></div>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  )
}

/** While the box restarts into the new firmware the page waits, then picks up where it was. */
export function Restarting() {
  return (
    <div className="flex min-h-dvh flex-col items-center justify-center px-6 text-center">
      <div className="size-12 animate-spin rounded-full border-4 border-slate-200 border-t-blue-600" />
      <h1 className="mt-6 text-2xl font-bold">Restarting with {FW_NEW}</h1>
      <p className="mt-2 text-slate-600">This page carries on by itself.</p>
    </div>
  )
}

/** The appliance's ports, with the free ones pulsing where the internet cable can go. */
export function Ports({ ctx }: { ctx: Ctx }) {
  const laptop = ctx.via === 'cable' ? 0 : -1
  const wan = ctx.wan === 'dead' ? ctx.sc.ports - 1 : -1
  return (
    <div className="flex justify-center gap-3">
      {Array.from({ length: ctx.sc.ports }, (_, i) => {
        const label = i === laptop ? 'This laptop' : i === wan ? 'Internet' : 'Free'
        return (
          <div key={i} className="flex flex-col items-center gap-1">
            <div className={cx('flex h-10 w-12 items-end justify-center rounded-md border-2 pb-1',
              i === laptop ? 'border-slate-400 bg-slate-100' : i === wan ? 'border-amber-500 bg-amber-50' : ctx.wan === 'none' ? 'animate-pulse border-dashed border-blue-500 bg-white' : 'border-dashed border-slate-300 bg-white')}>
              <div className="h-3 w-6 rounded-sm bg-slate-700" />
            </div>
            <span className="text-[11px] text-slate-500">{label}</span>
          </div>
        )
      })}
    </div>
  )
}

const iconBtn = 'flex size-11 shrink-0 items-center justify-center rounded-xl bg-slate-100 text-lg active:bg-slate-200'

/** A generated value the owner can keep, roll again (🎲) or replace (✎). */
function Generated({ value, setValue, roll, mono, big, min, name, copy, placeholder }: {
  value: string; setValue: (v: string) => void; roll: () => void; mono?: boolean; big?: boolean; min: number; name: string; copy?: boolean; placeholder?: string
}) {
  const [editing, setEditing] = useState(false)
  if (editing) return (
    <div>
      <input autoFocus name={name} autoComplete={name === 'password' ? 'new-password' : 'off'} value={value} onChange={(e) => setValue(e.target.value)} placeholder={placeholder ?? `At least ${min} characters`}
        className={cx('min-h-12 w-full rounded-xl border border-slate-300 bg-white px-3 text-lg', mono && 'font-mono')} />
      <button type="button" onClick={() => setEditing(false)} className="mt-2 text-sm font-semibold text-blue-600">Done</button>
    </div>
  )
  const buttons = (
    <>
      {copy && <button type="button" title="Copy" onClick={() => navigator.clipboard?.writeText(value)} className={iconBtn}>⧉</button>}
      <button type="button" title="Another suggestion" onClick={roll} className={iconBtn}>🎲</button>
      <button type="button" title="Write my own" onClick={() => setEditing(true)} className={iconBtn}>✎</button>
    </>
  )
  const text = <div className={cx('min-w-0 flex-1 break-words', mono && 'font-mono', big ? 'text-2xl font-semibold tracking-tight' : 'text-xl font-semibold')}>{value}</div>
  // A long value gets the whole width, with its buttons under it.
  if (big) return <div>{text}<div className="mt-3 flex justify-end gap-2">{buttons}</div></div>
  return <div className="flex items-center gap-2">{text}{buttons}</div>
}

/** The router's admin password: the root account. A suggestion to keep, roll again or replace. */
export function PasswordStep({ ctx, value, setValue }: { ctx: Ctx; value: string; setValue: (v: string) => void }) {
  return (
    <div>
      <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
      <p className="text-slate-600">This is the router's admin password. You need it to change any setting, on every phone or computer you manage the router from.</p>
      <p className="mt-2 font-semibold text-slate-900">Save it in your password manager, or write it down and keep it somewhere safe.</p>
      <div className={cx('mt-6 rounded-2xl bg-white p-4 ring-1 ring-slate-200', ctx.wide && 'flex items-center gap-5')}>
        {ctx.wide && <Qr text={value} className="size-28 shrink-0 rounded-xl bg-white p-1 ring-1 ring-slate-200" />}
        <div className="min-w-0 flex-1">
          <Generated value={value} setValue={setValue} roll={() => setValue(suggestPassword())} mono big min={12} name="password" copy />
          {ctx.wide && <p className="mt-2 text-xs text-slate-500">Scan it with your phone to keep a copy there.</p>}
        </div>
      </div>
    </div>
  )
}

/** The Wi-Fi everyone joins: a display name and a password. Radio details wait for the radio's own page. */
export function WifiStep({ ctx, ssid, setSsid, pass, setPass }: { ctx: Ctx; ssid: string; setSsid: (v: string) => void; pass: string; setPass: (v: string) => void }) {
  return (
    <div>
      <div className="text-sm font-semibold text-slate-500">Wi-Fi name</div>
      <p className="text-sm text-slate-500">What everyone sees in their list of Wi-Fi networks.</p>
      <div className="mt-2 rounded-2xl bg-white p-4 ring-1 ring-slate-200">
        <Generated value={ssid} setValue={setSsid} roll={() => setSsid(suggestWifiName(ctx.sc.nearby, ssid))} min={1} name="ssid" placeholder="Wi-Fi name" />
      </div>
      <div className="mt-6 text-sm font-semibold text-slate-500">Wi-Fi password</div>
      <p className="text-sm text-slate-500">You can share it later with a QR code from the app.</p>
      <div className="mt-2 rounded-2xl bg-white p-4 ring-1 ring-slate-200">
        <Generated value={pass} setValue={setPass} roll={() => setPass(suggestPassword())} mono min={8} name="wifi-password" />
      </div>
    </div>
  )
}

/** The phone set up over the setup Wi-Fi, which just took the household name. It rejoins, and the setup follows it. */
export function Rejoin({ wifi }: { wifi: { ssid: string; pass: string } }) {
  return (
    <div className="mx-auto flex min-h-dvh max-w-md flex-col justify-center px-6 py-10">
      <div className="text-center text-5xl">📶</div>
      <h1 className="mt-4 text-center text-2xl font-bold">Join {wifi.ssid}</h1>
      <p className="mt-3 text-center text-slate-600">The setup Wi-Fi is now {wifi.ssid}, so this phone drops off. Join it with this password, then open router.local again to carry on.</p>
      <div className="mt-6 rounded-2xl bg-white p-4 text-center shadow-sm">
        <div className="text-sm text-slate-500">{wifi.ssid}</div>
        <div className="mt-1 font-mono text-xl font-semibold break-words">{wifi.pass}</div>
      </div>
      <p className="mt-6 text-center font-mono text-blue-700">https://router.local</p>
    </div>
  )
}

/** Scan the LAN for everything on it: devices that never asked for an address, and units the router can adopt. */
export function NetworkStep({ ctx }: { ctx: Ctx }) {
  const [confirm, setConfirm] = useState<string | null>(null)
  if (ctx.scan === 'ask' || ctx.scan === 'skipped') return (
    <p className="text-center text-slate-600">Look for everything connected to your network, including switches and access points the router can manage.</p>
  )
  const was = ctx.sc.wifiFromAps
  return (
    <div className="divide-y divide-slate-100">
      <Row icon={ICON.router} name="This router" right={<Pill tone="green">Ready</Pill>} />
      {ctx.found.map((f) => {
        const st = ctx.adoption[f.id]
        const now = ctx.wifi
        return (
          <div key={f.id} className="py-1">
            <Row icon={ICON[f.kind]} name={unitName(ctx.sc, f)} right={
              !f.adoptable ? <Pill tone="grey">Reported</Pill>
                : st === 'adopted' ? <Pill tone="green">Adopted</Pill>
                : st === 'adopting' ? <Pill tone="blue">Adopting…</Pill>
                : confirm === f.id ? null : <Btn onClick={() => setConfirm(f.id)}>Adopt</Btn>
            } />
            {confirm === f.id && !st && (
              <div className="mb-2 ml-11 rounded-xl bg-amber-50 p-3 text-sm text-amber-900">
                Adopting replaces its current settings.
                {f.kind === 'ap' && was && now && (now.ssid !== was.ssid || now.pass !== was.pass) && (
                  now.ssid === was.ssid
                    ? <> Devices on {now.ssid} near it need the new password to get back on.</>
                    : <> Devices on {was.ssid} near it must join {now.ssid} instead.</>)}
                <div className="mt-2 flex gap-2">
                  <Btn tone="primary" onClick={() => { ctx.adopt(f.id); setConfirm(null) }}>Adopt</Btn>
                  <Btn tone="ghost" onClick={() => setConfirm(null)}>Cancel</Btn>
                </div>
              </div>
            )}
          </div>
        )
      })}
      {ctx.scan === 'scanning' && <div className="flex items-center gap-3 py-4 text-slate-500"><span className="size-5 animate-spin rounded-full border-2 border-slate-200 border-t-blue-600" />Scanning…</div>}
      {ctx.scan === 'done' && ctx.sc.scanFinds.map(([name, type]) => <Row key={name} icon={ICON[type]} name={name} right={<Pill tone="amber">❔ Untrusted</Pill>} />)}
    </div>
  )
}

/** Devices the router knows: asked for an address, or found by the scan. None reaches anything until Activate. */
export function KnownDevices({ ctx }: { ctx: Ctx }) {
  const [open, setOpen] = useState<string | null>(null)
  const k = ctx.known.find((d) => d.id === open)
  return (
    <>
      <div className="divide-y divide-slate-100">
        {ctx.known.map((d) => {
          const g = GROUPS.find((x) => x.id === d.groupId)!
          return (
            <button key={d.id} onClick={() => setOpen(d.id)} className="flex min-h-14 w-full items-center gap-3 py-2 text-left">
              <span className="w-8 text-center text-2xl">{ICON[d.type]}</span>
              <span className="min-w-0 flex-1 truncate font-medium">{d.name}</span>
              <Pill tone={d.groupId === 'untrusted' ? 'amber' : d.groupId === 'blackhole' ? 'dark' : d.groupId === 'default' ? 'green' : 'blue'}>{g.icon} {g.name}</Pill>
              <span className="text-slate-300">›</span>
            </button>
          )
        })}
      </div>
      {k && <DeviceSheet d={k} edit={(p) => ctx.editKnown(k.id, p)} close={() => setOpen(null)} />}
    </>
  )
}

function DeviceSheet({ d, edit, close }: { d: Known; edit: (p: Partial<Known>) => void; close: () => void }) {
  const [name, setName] = useState(d.name)
  return (
    <Sheet title={<span className="flex items-center gap-2"><span className="text-2xl">{ICON[d.type]}</span>{d.name}</span>} onClose={() => { edit({ name: name.trim() || d.name }); close() }}>
      <label className="block text-sm font-medium text-slate-500">Name
        <input value={name} onChange={(e) => setName(e.target.value)} className="mt-1 block min-h-12 w-full rounded-xl border border-slate-300 bg-white px-3 text-lg text-slate-900" />
      </label>
      {!d.me && (
        <div className="mt-5 grid grid-cols-2 gap-2">
          {GROUPS.map((g) => (
            <button key={g.id} onClick={() => edit({ groupId: g.id })}
              className={cx('flex min-h-14 items-center gap-2 rounded-xl px-3 text-left font-semibold ring-1', d.groupId === g.id ? 'bg-blue-600 text-white ring-blue-600' : 'bg-white ring-slate-200')}>
              <span className="text-xl">{g.icon}</span>{g.name}
            </button>
          ))}
        </div>
      )}
      <Btn tone="primary" className="mt-6 w-full" onClick={() => { edit({ name: name.trim() || d.name }); close() }}>Done</Btn>
    </Sheet>
  )
}

export function Row({ icon, name, right }: { icon: string; name: string; right?: ReactNode }) {
  return <div className="flex min-h-12 items-center gap-3 py-2"><span className="w-8 text-center text-2xl">{icon}</span><span className="min-w-0 flex-1 truncate font-medium">{name}</span>{right}</div>
}
export function Pill({ tone, children }: { tone: 'green' | 'grey' | 'blue' | 'amber' | 'dark' | 'red'; children: ReactNode }) {
  const c = { green: 'bg-emerald-100 text-emerald-800', grey: 'bg-slate-100 text-slate-600', blue: 'bg-blue-100 text-blue-800', amber: 'bg-amber-100 text-amber-900', dark: 'bg-slate-800 text-white', red: 'bg-red-100 text-red-800' }[tone]
  return <span className={cx('shrink-0 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap', c)}>{children}</span>
}
