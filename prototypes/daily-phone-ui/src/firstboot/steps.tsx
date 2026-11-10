// PROTOTYPE — pieces of our own first-boot pages that both variants reuse: the doorway, the check page (internet and
// firmware), the password, the Wi-Fi, the rejoin after a Wi-Fi rename, the known devices, the scan and adoption, Activate.
import { useState, type ReactNode } from 'react'
import { Btn, Qr, Sheet, cx } from '../ui'
import { ICON } from '../mock'
import { unitName, type Found, type Known, type Scenario, type Via } from './world'

export type Fw = 'hidden' | 'checking' | 'current' | 'available' | 'declined' | 'downloading' | 'installing' | 'restarting' | 'updated'
export type Scan = 'ask' | 'skipped' | 'scanning' | 'done'
export const FW_NOW = '0.9.0'
export const FW_NEW = '0.9.1'

export interface Ctx {
  sc: Scenario
  via: Via
  wide: boolean // laptop-width screen
  online: boolean
  checking: boolean
  fw: Fw
  fwProgress: number // 0..1 while downloading
  update: () => void
  declineUpdate: () => void
  password: string | null
  savePassword: (p: string) => void
  hasWifi: boolean // the box has radios, or there are access points to put the Wi-Fi on
  wifi: { ssid: string; pass: string } | null
  saveWifi: (w: { ssid: string; pass: string }) => void
  wifiCode: string // the generated suggestion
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
    <div className="flex min-h-dvh flex-col items-center justify-center px-6 py-10 text-center">
      <div className="text-6xl">{ICON.router}</div>
      <h1 className="mt-4 text-2xl font-bold">Set up your router</h1>
      <p className="mt-3 max-w-xs text-slate-600">On the next page your browser warns that the router's certificate isn't trusted. Accept it to continue.</p>
      <Btn tone="primary" className="mt-8 min-h-14 w-full max-w-xs text-base" onClick={start}>Continue</Btn>
    </div>
  )
}

/** The first HTTPS page: is there internet, and is there newer firmware? */
export function CheckStep({ ctx }: { ctx: Ctx }) {
  return (
    <div className="divide-y divide-slate-100">
      <div className="py-3">
        <Row icon={ICON.internet} name="Internet" right={
          <Pill tone={ctx.online ? 'green' : ctx.checking ? 'grey' : 'amber'}>{ctx.online ? 'Connected' : ctx.checking ? 'Checking…' : 'Not connected'}</Pill>
        } />
        {!ctx.online && !ctx.checking && <div className="mt-3"><Ports ctx={ctx} /></div>}
      </div>
      {ctx.fw !== 'hidden' && (
        <div className="py-3">
          <Row icon="⬆️" name="Firmware" right={
            ctx.fw === 'checking' ? <Pill tone="grey">Checking…</Pill>
              : ctx.fw === 'available' ? <Pill tone="blue">{FW_NEW} available</Pill>
              : ctx.fw === 'downloading' ? <Pill tone="blue">Downloading</Pill>
              : ctx.fw === 'installing' ? <Pill tone="blue">Installing</Pill>
              : ctx.fw === 'updated' ? <Pill tone="green">{FW_NEW}</Pill>
              : <Pill tone="grey">{FW_NOW}</Pill>
          } />
          {ctx.fw === 'available' && (
            <div className="mt-2 flex gap-2 pl-11">
              <Btn tone="primary" onClick={ctx.update}>Update now</Btn>
              <Btn tone="ghost" onClick={ctx.declineUpdate}>Not now</Btn>
            </div>
          )}
          {ctx.fw === 'downloading' && (
            <div className="mt-3 ml-11 h-2 overflow-hidden rounded-full bg-slate-100"><div className="h-full bg-blue-600 transition-all" style={{ width: `${Math.round(ctx.fwProgress * 100)}%` }} /></div>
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

/** The appliance's back panel when the WAN cable is missing or dead. Any free port takes it. */
export function Ports({ ctx }: { ctx: Ctx }) {
  const used = ctx.via === 'cable' ? 1 : 0
  return (
    <div className="flex justify-center gap-3">
      {Array.from({ length: ctx.sc.ports }, (_, i) => {
        const taken = i < used
        return (
          <div key={i} className="flex flex-col items-center gap-1">
            <div className={cx('flex h-10 w-12 items-end justify-center rounded-md border-2 pb-1', taken ? 'border-slate-400 bg-slate-100' : 'animate-pulse border-dashed border-blue-500 bg-blue-50')}>
              <div className="h-3 w-6 rounded-sm bg-slate-700" />
            </div>
            <span className="text-[11px] text-slate-500">{taken ? 'This laptop' : 'Free'}</span>
          </div>
        )
      })}
    </div>
  )
}

/** A secret to keep or replace: the root account's password, or the Wi-Fi code. */
function Secret({ suggestion, own, setOwn, value, setValue, qr, name, min }: {
  suggestion: string; own: boolean; setOwn: (b: boolean) => void; value: string; setValue: (v: string) => void; qr: boolean; name: string; min: number
}) {
  const [show, setShow] = useState(false)
  if (!own) return (
    <div className={cx('flex items-center gap-5', !qr && 'flex-col')}>
      {qr && <Qr text={suggestion} className="size-32 shrink-0 rounded-xl bg-white p-1 ring-1 ring-slate-200" />}
      <div className={cx('min-w-0 flex-1', qr ? 'text-left' : 'text-center')}>
        <div className="font-mono text-2xl font-semibold tracking-tight break-all">{suggestion}</div>
        <input type="password" name={name} autoComplete="new-password" value={suggestion} readOnly hidden />
        <div className={cx('mt-3 flex gap-2', !qr && 'justify-center')}>
          <Btn onClick={() => navigator.clipboard?.writeText(suggestion)}>Copy</Btn>
          <Btn tone="ghost" onClick={() => setOwn(true)}>Write my own</Btn>
        </div>
      </div>
    </div>
  )
  return (
    <div>
      <div className="flex gap-2">
        <input autoFocus type={show ? 'text' : 'password'} name={name} autoComplete="new-password" value={value} onChange={(e) => setValue(e.target.value)}
          placeholder={`At least ${min} characters`} className="min-h-12 min-w-0 flex-1 rounded-xl border border-slate-300 px-3 text-lg" />
        <Btn onClick={() => setShow(!show)}>{show ? 'Hide' : 'Show'}</Btn>
      </div>
      <Btn tone="ghost" className="mt-2" onClick={() => { setOwn(false); setValue('') }}>Use the suggestion</Btn>
    </div>
  )
}

/** The root account's password: a suggestion to keep, or the owner's own. */
export function PasswordForm({ ctx, suggestion, cta = 'Save password' }: { ctx: Ctx; suggestion: string; cta?: string }) {
  const [own, setOwn] = useState(false)
  const [pw, setPw] = useState('')
  const value = own ? pw : suggestion
  const ok = value.length >= 12
  return (
    <form onSubmit={(e) => { e.preventDefault(); if (ok) ctx.savePassword(value) }}>
      <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
      <Secret suggestion={suggestion} own={own} setOwn={setOwn} value={pw} setValue={setPw} qr={ctx.wide} name="password" min={12} />
      <button type="submit" disabled={!ok} className="mt-6 min-h-12 w-full rounded-xl bg-blue-600 font-semibold text-white disabled:opacity-40">{cta}</button>
    </form>
  )
}

/** The household Wi-Fi: a name and a generated code. Radio details wait until there are radios to tune. */
export function WifiForm({ ctx, cta = 'Save Wi-Fi' }: { ctx: Ctx; cta?: string }) {
  const [ssid, setSsid] = useState(ctx.wifi?.ssid ?? ctx.sc.wifiFromAps?.ssid ?? '')
  const [own, setOwn] = useState(false)
  const [pass, setPass] = useState('')
  const code = own ? pass : ctx.wifiCode
  const ok = ssid.trim().length > 0 && code.length >= 8
  return (
    <form onSubmit={(e) => { e.preventDefault(); if (ok) ctx.saveWifi({ ssid: ssid.trim(), pass: code }) }}>
      <label className="block text-sm font-medium text-slate-500">Name
        <input value={ssid} onChange={(e) => setSsid(e.target.value)} placeholder="Home" className="mt-1 block min-h-12 w-full rounded-xl border border-slate-300 px-3 text-lg text-slate-900" />
      </label>
      <div className="mt-5 text-sm font-medium text-slate-500">Code</div>
      <div className="mt-2"><Secret suggestion={ctx.wifiCode} own={own} setOwn={setOwn} value={pass} setValue={setPass} qr={false} name="wifi-code" min={8} /></div>
      <button type="submit" disabled={!ok} className="mt-6 min-h-12 w-full rounded-xl bg-blue-600 font-semibold text-white disabled:opacity-40">{cta}</button>
    </form>
  )
}

/** The phone set up over the setup Wi-Fi, which just took the household name. It rejoins, and the setup follows it. */
export function Rejoin({ wifi }: { wifi: { ssid: string; pass: string } }) {
  return (
    <div className="mx-auto flex min-h-dvh max-w-md flex-col justify-center px-6 py-10">
      <div className="text-center text-5xl">📶</div>
      <h1 className="mt-4 text-center text-2xl font-bold">Join {wifi.ssid}</h1>
      <p className="mt-3 text-center text-slate-600">The setup Wi-Fi is now {wifi.ssid}, so this phone drops off. Join it with this code, then open router.local again to carry on.</p>
      <div className="mt-6 rounded-2xl bg-white p-4 text-center shadow-sm">
        <div className="text-sm text-slate-500">{wifi.ssid}</div>
        <div className="mt-1 font-mono text-2xl font-semibold break-all">{wifi.pass}</div>
      </div>
      <p className="mt-6 text-center font-mono text-blue-700">https://router.local</p>
    </div>
  )
}

/** Devices that have asked for an address. None reaches anything until the router is activated. */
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
        {!ctx.known.length && <div className="py-6 text-center text-slate-400">Waiting for devices…</div>}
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

/** Ask before probing the network; then adopt units one at a time, because adopting replaces their settings. */
export function NetworkStep({ ctx }: { ctx: Ctx }) {
  const [confirm, setConfirm] = useState<string | null>(null)
  if (ctx.scan === 'ask' || ctx.scan === 'skipped') return (
    <div>
      <p className="text-slate-600">Look for switches and access points the router can manage. Scanning only asks; nothing on them changes.</p>
      <div className="mt-4 flex gap-2">
        <Btn tone="primary" className="flex-1" onClick={ctx.startScan}>Scan</Btn>
        {ctx.scan === 'ask' && <Btn tone="ghost" onClick={ctx.skipScan}>Skip</Btn>}
      </div>
    </div>
  )
  const wifiAfter = ctx.wifi
  return (
    <div className="divide-y divide-slate-100">
      <Row icon={ICON.router} name="This router" right={<Pill tone="green">Ready</Pill>} />
      {ctx.found.map((f) => {
        const st = ctx.adoption[f.id]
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
                {f.kind === 'ap' && ctx.sc.wifiFromAps && wifiAfter && (wifiAfter.ssid !== ctx.sc.wifiFromAps.ssid || wifiAfter.pass !== ctx.sc.wifiFromAps.pass) && (
                  wifiAfter.ssid === ctx.sc.wifiFromAps.ssid
                    ? <> Devices on {wifiAfter.ssid} near it need the new code to get back on.</>
                    : <> Devices on {ctx.sc.wifiFromAps.ssid} near it must join {wifiAfter.ssid} instead.</>)}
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
      {ctx.scan === 'done' && !ctx.found.length && <div className="py-4 text-slate-500">Nothing the router can manage.</div>}
    </div>
  )
}

export function ActivateButton({ ctx, className }: { ctx: Ctx; className?: string }) {
  return (
    <button disabled={!ctx.canActivate} onClick={ctx.activate}
      className={cx('min-h-14 w-full rounded-2xl bg-emerald-600 text-lg font-bold text-white shadow-sm active:bg-emerald-700 disabled:bg-slate-300 disabled:shadow-none', className)}>
      {ctx.canActivate ? 'Activate' : !ctx.password ? 'Activate · needs a password' : 'Activate · needs internet'}
    </button>
  )
}

export function Row({ icon, name, right }: { icon: string; name: string; right?: ReactNode }) {
  return <div className="flex min-h-12 items-center gap-3 py-2"><span className="w-8 text-center text-2xl">{icon}</span><span className="min-w-0 flex-1 truncate font-medium">{name}</span>{right}</div>
}
export function Pill({ tone, children }: { tone: 'green' | 'grey' | 'blue' | 'amber' | 'dark'; children: ReactNode }) {
  const c = { green: 'bg-emerald-100 text-emerald-800', grey: 'bg-slate-100 text-slate-600', blue: 'bg-blue-100 text-blue-800', amber: 'bg-amber-100 text-amber-900', dark: 'bg-slate-800 text-white' }[tone]
  return <span className={cx('shrink-0 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap', c)}>{children}</span>
}
