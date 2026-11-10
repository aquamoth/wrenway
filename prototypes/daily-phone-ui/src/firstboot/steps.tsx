// PROTOTYPE — the pages of the first-boot wizard: the doorway, the check page (internet and firmware), the admin password,
// the Wi-Fi, the scan of the LAN with a page per unit found, the known devices, and Activate. The wizard's own buttons
// live in variants.tsx; these pages only hold content and row actions. Standing rule: declutter. Values are edited in
// place, lists open a page per item with a chevron, and nothing repeats what a button already says.
import { useEffect, useState, type ReactNode } from 'react'
import { Btn, Qr, cx, useCopy } from '../ui'
import { ICON } from '../mock'
import { suggestPassword, suggestWifiName, type Found, type Known, type Scenario, type Via } from './world'

export type Wan = 'on' | 'dead' | 'none' // works · cable in but no internet · no cable
export type FwWorld = 'current' | 'new' | 'security'
export type Fw = 'hidden' | 'checking' | 'current' | 'available' | 'declined' | 'downloading' | 'installing' | 'restarting' | 'updated'
export type Scan = 'ask' | 'skipped' | 'scanning' | 'done'
export const FW_NOW = '0.9.0'
export const FW_NEW = '0.9.1'
const NOTES = `https://github.com/aquamoth/wrenway/releases/tag/v${FW_NEW}`

/**
 * One switch or access point the scan found. Adoptable units get adopted. The rest get set up by hand, checked, and then
 * trusted, which makes them Reported: on the map with their problems, but configured by hand.
 */
export type UnitStatus = 'new' | 'adopting' | 'adopted' | 'verifying' | 'verified'
export interface Unit { status: UnitStatus; trusted: boolean; blackhole: boolean; name: string }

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
  hasWifi: boolean // the box has radios, or the scan adopted or trusted access points
  oldWifi: { ssid: string; pass: string } | null // read from an adopted access point
  wifi: { ssid: string; pass: string } | null
  saveWifi: (w: { ssid: string; pass: string } | null) => void
  known: Known[]
  editKnown: (id: string, patch: Partial<Known>) => void
  scan: Scan
  startScan: () => void
  skipScan: () => void
  found: Found[] // every unit any scan has found
  units: Record<string, Unit>
  adopt: (id: string) => void
  verify: (id: string) => void
  trust: (id: string) => void
  setBlackhole: (id: string, on: boolean) => void
  renameUnit: (id: string, name: string) => void
  // The AI path. Offered only where it can be delivered: on a computer, with internet.
  canOfferAgent: boolean
  aiChosen: boolean
  chooseAi: (on: boolean) => void
  linked: string[] // names of the agents that have linked, from the router
  canActivate: boolean
  activate: () => void
}

export const GROUPS = [
  { id: 'home', name: 'Home', icon: '🏠' },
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

/** The first HTTPS page: is there internet, and is there newer firmware? The old version's colour carries the severity. */
export function CheckStep({ ctx }: { ctx: Ctx }) {
  const behind = ctx.fw === 'available' || ctx.fw === 'declined'
  const newer = behind || ctx.fw === 'downloading' || ctx.fw === 'installing' || ctx.fw === 'updated'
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
          <div className="flex min-h-12 items-center gap-3 py-2">
            <span className="w-8 text-center text-2xl">⬆️</span>
            <div className="min-w-0 flex-1">
              <div className="font-medium">Firmware</div>
              {newer && <a href={NOTES} target="_blank" rel="noreferrer" className="text-sm text-blue-600">Release notes ↗</a>}
            </div>
            {ctx.fw === 'checking' ? <Pill tone="grey">Checking…</Pill>
              : ctx.fw === 'downloading' ? <Pill tone="blue">Downloading</Pill>
              : ctx.fw === 'installing' ? <Pill tone="blue">Installing</Pill>
              : ctx.fw === 'updated' ? <Pill tone="green">{FW_NEW}</Pill>
              : behind ? <Pill tone={ctx.fwKind === 'security' ? 'red' : 'amber'}>{FW_NOW}</Pill>
              : <Pill tone="green">{FW_NOW}</Pill>}
          </div>
          {ctx.fw === 'downloading' && (
            <div className="mt-1 ml-11 h-2 overflow-hidden rounded-full bg-slate-100"><div className="h-full bg-blue-600 transition-all" style={{ width: `${Math.round(ctx.fwProgress * 100)}%` }} /></div>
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

/** The usual eye: open to reveal, struck through to hide. Stroke only, so it stays quiet next to the value. */
function Eye({ open }: { open: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className="size-6" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round">
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z" /><circle cx="12" cy="12" r="3" />
      {!open && <path d="M4 4l16 16" />}
    </svg>
  )
}

/** A value edited in place: a borderless input in a card. Its actions sit under it, so the value gets the full width. */
function Box({ children }: { children: ReactNode }) {
  return <div className="flex items-center gap-2 rounded-2xl bg-white px-4 py-3 ring-1 ring-slate-200 focus-within:ring-2 focus-within:ring-blue-500">{children}</div>
}
const quiet = 'min-h-10 rounded-lg px-2 text-sm font-semibold text-blue-600 active:bg-blue-50'
const bare = 'w-full min-w-0 bg-transparent py-1 outline-none placeholder:text-slate-300'

/** The router's admin password: the root account. Shown by default; a quiet eye in the field hides it from onlookers.
 *  Browsers don't offer a reveal toggle of their own (only Edge does, and only while typing), so the field brings one. */
export function PasswordStep({ ctx, value, setValue }: { ctx: Ctx; value: string; setValue: (v: string) => void }) {
  const [show, setShow] = useState(true)
  const [copied, copy] = useCopy()
  return (
    <div>
      <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
      <p className="text-slate-600">This is the router's admin password. You need it to change any setting, on every phone or computer you manage the router from.</p>
      <p className="mt-2 font-semibold text-slate-900">Save it in your password manager, or write it down and keep it somewhere safe.</p>
      <div className="mt-6">
        <Box>
          <input type={show ? 'text' : 'password'} name="password" autoComplete="new-password" spellCheck={false} value={value} onChange={(e) => setValue(e.target.value)}
            placeholder="At least 12 characters" className={cx(bare, 'font-mono text-xl font-semibold')} />
          <button type="button" aria-label={show ? 'Hide password' : 'Show password'} onClick={() => setShow(!show)} className="shrink-0 p-1 text-slate-400 active:text-slate-600"><Eye open={!show} /></button>
        </Box>
        <div className="mt-2 flex justify-between">
          <button type="button" onClick={() => setValue(suggestPassword())} className={quiet}>🎲 New password</button>
          <button type="button" onClick={() => copy(value)} className={quiet}>{copied ? '✓ Copied' : '⧉ Copy'}</button>
        </div>
        {value.length > 0 && value.length < 12 && <p className="mt-1 text-sm text-amber-700">At least 12 characters.</p>}
        {/* On a laptop, the phone can scan it into its own password manager. Hidden with the password. */}
        {ctx.wide && show && (
          <div className="mt-4 flex items-center gap-4">
            <Qr text={value} className="size-24 shrink-0 rounded-xl bg-white p-1 ring-1 ring-slate-200" />
            <p className="text-sm text-slate-500">Scan it with your phone to keep a copy there.</p>
          </div>
        )}
      </div>
    </div>
  )
}

/** The Wi-Fi everyone joins: a display name and a password. Radio details wait for each radio's own page. */
export function WifiStep({ ctx, ssid, setSsid, pass, setPass }: { ctx: Ctx; ssid: string; setSsid: (v: string) => void; pass: string; setPass: (v: string) => void }) {
  const byHand = ctx.found.filter((f) => f.kind === 'ap' && ctx.units[f.id].trusted && !ctx.units[f.id].blackhole).map((f) => ctx.units[f.id].name)
  return (
    <div>
      {ctx.oldWifi && ssid === ctx.oldWifi.ssid && pass === ctx.oldWifi.pass && <p className="mb-5 text-slate-600">Your access points already use these. Keep them, and nothing has to join again.</p>}
      <div className="text-sm font-semibold text-slate-500">Wi-Fi name</div>
      <p className="text-sm text-slate-500">What everyone sees in their list of Wi-Fi networks.</p>
      <div className="mt-2">
        <Box><input name="ssid" autoComplete="off" value={ssid} onChange={(e) => setSsid(e.target.value)} placeholder="Wi-Fi name" className={cx(bare, 'text-xl font-semibold')} /></Box>
        <button type="button" onClick={() => setSsid(suggestWifiName(ctx.sc.nearby, ssid))} className={cx(quiet, 'mt-2')}>🎲 New name</button>
      </div>
      <div className="mt-6 text-sm font-semibold text-slate-500">Wi-Fi password</div>
      <p className="text-sm text-slate-500">You can share it later with a QR code from the app.</p>
      <div className="mt-2">
        <Box><input name="wifi-key" autoComplete="off" data-bwignore data-1p-ignore spellCheck={false} value={pass} onChange={(e) => setPass(e.target.value)} placeholder="At least 8 characters" className={cx(bare, 'font-mono text-lg font-semibold')} /></Box>
        <button type="button" onClick={() => setPass(suggestPassword())} className={cx(quiet, 'mt-2')}>🎲 New password</button>
      </div>
      {byHand.length > 0 && <p className="mt-6 text-slate-600">The router can't change {byHand.join(' or ')}: set the same name and password on {byHand.length > 1 ? 'them' : 'it'} by hand.</p>}
    </div>
  )
}

/**
 * What a second device sees while another holds setup. Only one device drives setup at a time, but the owner may switch:
 * the new device takes over, the old one loses its session, and the wizard starts again here with what was saved.
 * Once the admin password exists, taking over needs it, like any other login.
 */
export function TakeOver({ holder, password, take, cancel }: { holder: string; password: string | null; take: () => void; cancel: () => void }) {
  const [pw, setPw] = useState('')
  const wrong = !!password && pw.length >= password.length && pw !== password
  return (
    <div className="mx-auto flex min-h-dvh max-w-md flex-col justify-center px-6 py-10">
      <div className="text-center text-6xl">{ICON.router}</div>
      <h1 className="mt-4 text-center text-2xl font-bold">Setup is running on another device</h1>
      <p className="mt-3 text-center text-slate-600">{holder} is setting up the router. Take over to carry on here instead; {holder.toLowerCase()} is logged out.</p>
      {password && (
        <form className="mt-6" onSubmit={(e) => { e.preventDefault(); if (pw === password) take() }}>
          <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
          <div className="text-sm font-semibold text-slate-500">Admin password</div>
          <div className="mt-1"><Box><input type="password" name="password" autoComplete="current-password" value={pw} onChange={(e) => setPw(e.target.value)} className={cx(bare, 'font-mono text-lg')} /></Box></div>
          {wrong && <p className="mt-1 text-sm text-red-700">That isn't the admin password.</p>}
          {import.meta.env.DEV && <button type="button" onClick={() => setPw(password)} className="mt-2 rounded-lg bg-fuchsia-700 px-2 py-1 text-xs font-bold text-white">▶ Password manager fills it in</button>}
        </form>
      )}
      <button disabled={!!password && pw !== password} onClick={take} className="mt-8 min-h-14 w-full rounded-2xl bg-blue-600 text-lg font-bold text-white disabled:bg-slate-300">Take over setup</button>
      <button onClick={cancel} className="mt-2 min-h-11 w-full rounded-xl font-semibold text-blue-600">Leave it there</button>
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

const unitLine = (f: Found, u: Unit) =>
  u.blackhole ? '🕳️ Black hole'
    : u.status === 'adopting' ? 'Adopting…'
    : u.status === 'adopted' ? 'Adopted'
    : u.status === 'verifying' ? 'Checking…'
    : u.trusted ? 'Reported'
    : u.status === 'verified' ? 'Checked, not trusted yet'
    : f.adoptable ? 'Ready to adopt' : 'Needs setting up by hand'
const settled = (u: Unit) => !u.blackhole && (u.status === 'adopted' || u.trusted)

/** Scan the LAN. Each switch or access point found opens its own bottom sheet. */
export function NetworkStep({ ctx }: { ctx: Ctx }) {
  const [open, setOpen] = useState<string | null>(null)
  const f = ctx.found.find((x) => x.id === open)
  if (ctx.scan === 'ask' || ctx.scan === 'skipped') return (
    <p className="text-center text-slate-600">Look for everything connected to your network, including switches and access points the router can manage.</p>
  )
  return (
    <>
      <div className="divide-y divide-slate-100">
        {ctx.found.map((x) => {
          const u = ctx.units[x.id]
          return (
            <button key={x.id} onClick={() => setOpen(x.id)} className="flex min-h-14 w-full items-center gap-3 py-2 text-left">
              <span className="w-8 text-center text-2xl">{ICON[x.kind]}</span>
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium">{u.name}</span>
                <span className={cx('block text-sm', settled(u) ? 'text-emerald-700' : 'text-slate-500')}>{unitLine(x, u)}</span>
              </span>
              <span className="text-slate-300">›</span>
            </button>
          )
        })}
        <ScanLine ctx={ctx} />
        {ctx.scan === 'done' && !ctx.found.length && <div className="py-4 text-center text-slate-500">No switches or access points found.</div>}
      </div>
      {f && <UnitSheet ctx={ctx} f={f} close={() => setOpen(null)} />}
    </>
  )
}

function ScanLine({ ctx }: { ctx: Ctx }) {
  if (ctx.scan !== 'scanning') return null
  return <div className="flex items-center gap-3 py-4 text-slate-500"><span className="size-5 animate-spin rounded-full border-2 border-slate-200 border-t-blue-600" />Scanning…</div>
}

/**
 * An action at the bottom of a page or a bottom sheet. `primary` is emphasis: the one action recommended now.
 * `leaves` is effect: it moves to another page or puts the sheet away, instead of acting on what is on screen.
 */
export interface Action { label: string; onClick?: () => void; primary?: boolean; leaves?: boolean; disabled?: boolean; tone?: 'go' }

/**
 * The action bar. Order follows effect: actions that stay on the screen sit above actions that leave it, so the way out
 * is always the lowest button. Within each group the primary comes first. At most one primary.
 */
export function ActionBar({ actions, leave }: { actions: Action[]; leave?: (a: Action) => void }) {
  const group = (l: boolean) => actions.filter((a) => !!a.leaves === l).sort((a, b) => Number(!!b.primary) - Number(!!a.primary))
  return (
    <div className="flex flex-col gap-2">
      {[...group(false), ...group(true)].map((a) => (
        <button key={a.label} disabled={a.disabled}
          onClick={(e) => { e.currentTarget.blur(); if (a.leaves && leave) leave(a); else a.onClick?.() }}
          className={cx('w-full font-semibold outline-none focus-visible:ring-2 focus-visible:ring-blue-500 focus-visible:ring-offset-2',
            a.primary
              ? cx('min-h-14 rounded-2xl text-lg font-bold text-white disabled:bg-slate-300', a.tone === 'go' ? 'bg-emerald-600 active:bg-emerald-700' : 'bg-blue-600 active:bg-blue-700')
              : 'min-h-11 rounded-xl text-blue-600 active:bg-blue-50 disabled:opacity-40')}>
          {a.label}
        </button>
      ))}
    </div>
  )
}

/**
 * A bottom sheet with no ✕: the drag handle, a tap on the backdrop or Esc dismisses it. Edits in it apply as they are
 * made, so dismissing never loses anything. Its actions follow the action bar's rules.
 */
export function BottomSheet({ onClose, head, children, actions }: { onClose: () => void; head: ReactNode; children?: ReactNode; actions: Action[] }) {
  const [leaving, setLeaving] = useState(false)
  // A leaving action applies once the sheet is away, so its content doesn't change under the slide.
  const close = (then?: () => void) => { if (!leaving) { setLeaving(true); setTimeout(() => { then?.(); onClose() }, 200) } }
  useEffect(() => {
    const h = (e: KeyboardEvent) => { if (e.key === 'Escape') close() }
    addEventListener('keydown', h)
    document.body.style.overflow = 'hidden'
    return () => { removeEventListener('keydown', h); document.body.style.overflow = '' }
  })
  return (
    <div className="fixed inset-0 z-40 flex items-end justify-center @3xl:items-center">
      {/* Only the backdrop fades; the sheet itself stays opaque while it slides. */}
      <div onClick={() => close()} className={cx('absolute inset-0 bg-black/40', leaving ? 'fb-fade-out' : 'fb-fade-in')} />
      <div className={cx('relative flex max-h-[92%] w-full flex-col rounded-t-3xl bg-slate-50 @3xl:max-w-lg @3xl:rounded-3xl', leaving ? 'fb-sheet-out' : 'fb-sheet-in')}>
        <button aria-label="Dismiss" onClick={() => close()} className="mx-auto flex h-6 w-16 shrink-0 items-center justify-center"><span className="h-1.5 w-10 rounded-full bg-slate-300" /></button>
        <div className="px-5">{head}</div>
        <div className="overflow-y-auto px-5 pt-4">{children}</div>
        <div className="px-5 pt-4 pb-6"><ActionBar actions={actions} leave={(a) => close(a.onClick)} /></div>
      </div>
    </div>
  )
}

/** The sheet's head: the item's icon and its name, edited in place. */
function NameHead({ icon, name, rename, placeholder }: { icon: string; name: string; rename?: (n: string) => void; placeholder: string }) {
  return (
    <div className="flex items-center gap-3">
      <span className="text-3xl">{icon}</span>
      {rename
        ? <div className="min-w-0 flex-1 rounded-xl px-2 ring-1 ring-slate-200 focus-within:ring-2 focus-within:ring-blue-500"><input value={name} onChange={(e) => rename(e.target.value)} placeholder={placeholder} className={cx(bare, 'text-xl font-bold')} /></div>
        : <h2 className="text-xl font-bold">{name}</h2>}
    </div>
  )
}

/** A unit's sheet: its name, its ports, then adopt it, or set it up by hand, check it and trust it. */
function UnitSheet({ ctx, f, close }: { ctx: Ctx; f: Found; close: () => void }) {
  const u = ctx.units[f.id]
  const [confirm, setConfirm] = useState(false)
  const wifi = ctx.wifi
  const children = ctx.found.filter((x) => x.parent === f.id).length
  const used = f.ports ? Math.min(f.ports, 1 + children + Math.floor(f.ports / 3)) : 0
  const what = f.kind === 'ap' ? 'access point' : 'switch'
  const steps = f.kind === 'ap'
    ? ['Turn off its own DHCP server.', 'Set it to access point (bridge) mode.', wifi ? `Set its Wi-Fi to ${wifi.ssid}, with the password from the Wi-Fi page.` : 'Leave its Wi-Fi for now: you choose the name and password next.']
    : ['Turn off its own DHCP server.', 'Put every port on the same network, with no VLANs.']
  const checks = u.status === 'adopted'
    ? ['Settings replaced', 'Reachable', ...(f.kind === 'ap' && wifi ? [`Broadcasting ${wifi.ssid}`] : [])]
    : ['No DHCP server', f.kind === 'ap' ? 'Bridge mode' : 'One network on every port', ...(f.kind === 'ap' && wifi ? [`Broadcasting ${wifi.ssid}`] : [])]
  const hole: Action = { label: 'Move to the Black hole', onClick: () => ctx.setBlackhole(f.id, true) }
  const done: Action = { label: 'Done', primary: true, leaves: true }

  let body: ReactNode
  let actions: Action[]
  if (u.blackhole) {
    body = <p className="text-slate-600">In the Black hole. It seems online, but everything it sends is logged and dropped.</p>
    actions = [done, { label: 'Take it out of the Black hole', onClick: () => ctx.setBlackhole(f.id, false) }]
  } else if (u.status === 'adopting' || u.status === 'verifying') {
    body = <div className="flex items-center gap-3 text-slate-600"><span className="size-5 animate-spin rounded-full border-2 border-slate-200 border-t-blue-600" />{u.status === 'adopting' ? 'Adopting…' : 'Checking its settings…'}</div>
    actions = []
  } else if (u.status === 'adopted' || u.trusted) {
    body = <ul>{checks.map((c) => <li key={c} className="flex gap-3 py-1"><span className="text-emerald-600">✓</span>{c}</li>)}</ul>
    actions = [done]
  } else if (u.status === 'verified') {
    body = (
      <>
        <ul>{checks.map((c) => <li key={c} className="flex gap-3 py-1"><span className="text-emerald-600">✓</span>{c}</li>)}</ul>
        <p className="mt-3 text-slate-600">Trust it to make it part of your network. The router shows it on the map and reports its problems, but can't change its settings.</p>
      </>
    )
    actions = [{ label: 'Trust', primary: true, leaves: true, onClick: () => ctx.trust(f.id) }, hole]
  } else if (f.adoptable) {
    body = (
      <p className="text-slate-600">The router can manage this {what}. Adopting replaces its current settings.
        {f.kind === 'ap' && (wifi ? <> Its Wi-Fi becomes {wifi.ssid}.</> : <> Its Wi-Fi name and password carry over to the Wi-Fi page.</>)}
      </p>
    )
    actions = confirm
      ? [{ label: 'Replace its settings', primary: true, leaves: true, onClick: () => { ctx.adopt(f.id); setConfirm(false) } }, { label: 'Cancel', onClick: () => setConfirm(false) }]
      : [{ label: 'Adopt', primary: true, onClick: () => setConfirm(true) }, hole]
  } else {
    body = (
      <>
        <p className="text-slate-600">The router can't manage this one. Set it up by hand from its own settings page:</p>
        <ol className="mt-2 list-decimal space-y-1 pl-5">{steps.map((s) => <li key={s}>{s}</li>)}</ol>
      </>
    )
    actions = [{ label: 'Check its settings', primary: true, onClick: () => ctx.verify(f.id) }, hole]
  }

  return (
    <BottomSheet onClose={close} head={<NameHead icon={ICON[f.kind]} name={u.name} rename={(n) => ctx.renameUnit(f.id, n)} placeholder={`Name this ${what}`} />} actions={actions}>
      {f.ports && (
        <div className="mb-4">
          <div className="text-sm font-semibold text-slate-500">{f.ports} ports</div>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {Array.from({ length: f.ports }, (_, i) => (
              <div key={i} className={cx('flex h-8 w-9 items-center justify-center rounded-md border-2 text-[11px] font-semibold', i < used ? 'border-emerald-500 bg-emerald-50 text-emerald-800' : 'border-slate-200 bg-white text-slate-400')}>{i + 1}</div>
            ))}
          </div>
        </div>
      )}
      <div className="rounded-2xl bg-white p-4">{body}</div>
    </BottomSheet>
  )
}

/** Devices the router knows: asked for an address, or found by a scan. None reaches anything until Activate. */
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
              <Pill tone={d.groupId === 'untrusted' ? 'amber' : d.groupId === 'blackhole' ? 'dark' : d.groupId === 'home' ? 'green' : 'blue'}>{g.icon} {g.name}</Pill>
              <span className="text-slate-300">›</span>
            </button>
          )
        })}
        <ScanLine ctx={ctx} />
      </div>
      {k && <DeviceSheet d={k} edit={(p) => ctx.editKnown(k.id, p)} close={() => setOpen(null)} />}
    </>
  )
}

/** A device's sheet: its name, edited in place, and the group it belongs in. Picking a group is the decision. */
function DeviceSheet({ d, edit, close }: { d: Known; edit: (p: Partial<Known>) => void; close: () => void }) {
  return (
    <BottomSheet onClose={close} head={<NameHead icon={ICON[d.type]} name={d.name} rename={(name) => edit({ name })} placeholder="Name this device" />} actions={[{ label: 'Done', primary: true, leaves: true }]}>
      {d.me
        ? <p className="text-slate-600">This is the device you're setting up with. It stays in Home.</p>
        : (
          <div className="grid grid-cols-2 gap-2">
            {GROUPS.map((g) => (
              <button key={g.id} onClick={() => edit({ groupId: g.id })}
                className={cx('flex min-h-14 items-center gap-2 rounded-xl px-3 text-left font-semibold ring-1', d.groupId === g.id ? 'bg-blue-600 text-white ring-blue-600' : 'bg-white ring-slate-200')}>
                <span className="text-xl">{g.icon}</span>{g.name}
              </button>
            ))}
          </div>
        )}
    </BottomSheet>
  )
}

type AgentClient = 'claude' | 'codex'
type Os = 'mac' | 'linux' | 'windows'
const AGENT_NAMES: Record<AgentClient, string> = { claude: 'Claude Code', codex: 'Codex' }
const OS_NAMES: Record<Os, string> = { mac: 'macOS', linux: 'Linux', windows: 'Windows' }
const thisOs = (): Os => (/Windows/i.test(navigator.userAgent) ? 'windows' : /Mac/i.test(navigator.userAgent) ? 'mac' : 'linux')

/** A small segmented choice. */
function Segments<T extends string>({ value, set, options }: { value: T; set: (v: T) => void; options: [T, string][] }) {
  return (
    <div className="flex rounded-xl bg-slate-200/70 p-1">
      {options.map(([v, l]) => (
        <button key={v} type="button" onClick={() => set(v)} className={cx('min-h-10 flex-1 rounded-lg text-sm font-semibold', value === v ? 'bg-white shadow-sm' : 'text-slate-600')}>{l}</button>
      ))}
    </div>
  )
}

export type { AgentClient }

/**
 * Link an AI agent from this computer, in two parts. First the offer: what the agent does, what it needs, and which
 * one. The copied command, which is long and technical, only shows when the owner asks for it. It checks the router's
 * certificate against its fingerprint, makes that CLI trust it, adds the router and opens the browser to approve.
 * The page notices the link by itself; the wizard's own button carries the state.
 */
export function AgentStep({ ctx, client, setClient, shown }: { ctx: Ctx; client: AgentClient; setClient: (c: AgentClient) => void; shown: boolean }) {
  const [os, setOs] = useState<Os>(thisOs)
  const [copied, copy] = useCopy()
  const [info, setInfo] = useState<{ commands: Record<AgentClient, Record<Os, string>> } | null | 'down'>(null)
  useEffect(() => { if (shown && !info) fetch('/stub/link/info').then((r) => r.json()).then(setInfo).catch(() => setInfo('down')) }, [shown, info])
  const cmd = info && info !== 'down' ? info.commands[client][os] : ''
  if (!shown) return (
    <div>
      <p className="text-slate-600">An AI agent on this computer can finish the setup with you: scan your network, adopt what it finds, set up the Wi-Fi and sort your devices. You see everything it does here, and you can carry on by hand at any time.</p>
      <p className="mt-3 text-slate-600">You need Claude Code or Codex installed, with your own subscription.</p>
      <div className="mt-6 grid grid-cols-2 gap-3">
        {(['claude', 'codex'] as const).map((c) => (
          <button key={c} type="button" onClick={() => setClient(c)}
            className={cx('min-h-20 rounded-2xl text-lg font-bold ring-1', client === c ? 'bg-blue-600 text-white ring-blue-600' : 'bg-white ring-slate-200')}>{AGENT_NAMES[c]}</button>
        ))}
      </div>
    </div>
  )
  return (
    <div>
      <p className="text-slate-600">Paste this into a terminal on this computer. It checks that it is talking to this router, links {AGENT_NAMES[client]} and opens your browser to approve.</p>
      <div className="mt-4"><Segments value={os} set={setOs} options={[['mac', OS_NAMES.mac], ['linux', OS_NAMES.linux], ['windows', OS_NAMES.windows]]} /></div>
      {info === 'down'
        ? <p className="mt-3 rounded-2xl bg-amber-50 p-4 text-sm text-amber-900">Prototype: start <code>ai-link-stub</code> for the commands.</p>
        : (
          // Copy sits in the box's corner, so it stays in view however long the command is.
          <div className="relative mt-3">
            <pre className="max-h-40 overflow-auto rounded-2xl bg-slate-900 p-4 pr-20 text-xs leading-relaxed break-all whitespace-pre-wrap text-slate-100">{cmd || '…'}</pre>
            <button type="button" disabled={!cmd} onClick={() => copy(cmd)}
              className="absolute top-2 right-2 rounded-lg bg-white/15 px-3 py-1.5 text-sm font-semibold text-white active:bg-white/25">{copied ? '✓ Copied' : '⧉ Copy'}</button>
          </div>
        )}
      {ctx.linked.length > 0 && (
        <div className="mt-4 divide-y divide-slate-100">
          {ctx.linked.map((n) => <Row key={n} icon="🤖" name={n} right={<Pill tone="green">Linked</Pill>} />)}
        </div>
      )}
    </div>
  )
}
export const agentName = (c: string) => AGENT_NAMES[c as AgentClient] ?? c

/**
 * The consent page, reached from the router's /authorize when the CLI opens the browser. The owner's own browser
 * already holds a session from setting the admin password, so linking is one tap. A browser without that session (the
 * CLI opened a different one) must give the admin password. It posts straight back to the router, which returns to
 * the CLI.
 */
export function Consent({ id, client, wrong }: { id: string; client: string; wrong: boolean }) {
  const [signedIn, setSignedIn] = useState<boolean | null>(null)
  const [open, setOpen] = useState<boolean | null>(null)
  useEffect(() => { fetch('/stub/session').then((r) => r.json()).then((j) => setSignedIn(!!j.signedIn)).catch(() => setSignedIn(false)) }, [])
  useEffect(() => { fetch(`/stub/authorize/request/${encodeURIComponent(id)}`).then((r) => setOpen(r.ok)).catch(() => setOpen(false)) }, [id])
  if (signedIn === null || open === null) return null
  // The wizard's Cancel withdrew this request, or it was already answered.
  if (!open) return (
    <div className="mx-auto flex w-full max-w-md flex-1 flex-col px-5 pt-14 text-center">
      <div className="text-6xl">🤖</div>
      <h1 className="mt-6 text-3xl font-bold">No longer waiting for {client}</h1>
      <p className="mt-4 text-slate-600">The router isn't waiting for this link any more. To link {client}, start again from the setup page.</p>
    </div>
  )
  return (
    <form method="post" action="/stub/authorize/decide" className="mx-auto flex w-full max-w-md flex-1 flex-col px-5 pt-14">
      <input type="hidden" name="req" value={id} />
      <div className="text-center text-6xl">🤖</div>
      <h1 className="mt-6 text-center text-3xl font-bold">Link {client}?</h1>
      <p className="mt-4 text-center text-slate-600">{client} on this computer gets the same rights as you: it can change any setting on the router. You can unlink it at any time.</p>
      {!signedIn && (
        <>
          <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
          <div className="mt-8 text-sm font-semibold text-slate-500">Admin password</div>
          <div className="mt-1">
            <Box><input autoFocus type="password" name="password" autoComplete="current-password" className={cx(bare, 'font-mono text-xl font-semibold')} /></Box>
          </div>
          {wrong && <p className="mt-2 text-sm text-red-700">That isn't the admin password.</p>}
        </>
      )}
      <div className="flex-1" />
      <div className="sticky bottom-0 -mx-5 flex flex-col gap-2 bg-slate-50/95 px-5 pt-3 pb-5">
        <button name="allow" value="1" className="min-h-14 w-full rounded-2xl bg-blue-600 text-lg font-bold text-white active:bg-blue-700">Link {client}</button>
        <button name="allow" value="0" className="min-h-11 w-full rounded-xl font-semibold text-blue-600 active:bg-blue-50">Don't link</button>
      </div>
    </form>
  )
}

export function Row({ icon, name, right }: { icon: string; name: string; right?: ReactNode }) {
  return <div className="flex min-h-12 items-center gap-3 py-2"><span className="w-8 text-center text-2xl">{icon}</span><span className="min-w-0 flex-1 truncate font-medium">{name}</span>{right}</div>
}
export function Pill({ tone, children }: { tone: 'green' | 'grey' | 'blue' | 'amber' | 'dark' | 'red'; children: ReactNode }) {
  const c = { green: 'bg-emerald-100 text-emerald-800', grey: 'bg-slate-100 text-slate-600', blue: 'bg-blue-100 text-blue-800', amber: 'bg-amber-100 text-amber-900', dark: 'bg-slate-800 text-white', red: 'bg-red-100 text-red-800' }[tone]
  return <span className={cx('shrink-0 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap', c)}>{children}</span>
}
