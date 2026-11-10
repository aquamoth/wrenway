// PROTOTYPE — the first-boot wizard on https://router.local, after the doorway. The owner chose the wizard (variant A);
// the one-page variant B is in the branch history. Order: internet and firmware, admin password, scan the LAN and adopt,
// Wi-Fi (when the box has radios, or the scan brought access points), known devices, Activate. One primary button at the bottom drives the wizard; at most
// one quiet alternative sits under it. Back is always there; Forward only returns to pages already visited.
import { useEffect, useState } from 'react'
import { cx } from '../ui'
import { CheckStep, FW_NEW, KnownDevices, NetworkStep, PasswordStep, WifiStep, type Ctx } from './steps'
import { suggestPassword, suggestWifiName } from './world'

type Step = 'check' | 'password' | 'wifi' | 'network' | 'devices' | 'ready'
interface Action { label: string; onClick: () => void; disabled?: boolean; tone?: 'go' }

export function Wizard({ ctx }: { ctx: Ctx }) {
  // The scan comes before the Wi-Fi: access points it adopts or trusts are what give a plain box Wi-Fi at all, and
  // adopting one reads its current name and password, so the Wi-Fi page can offer to keep them.
  const steps: Step[] = ['check', 'password', 'network', ...(ctx.hasWifi ? ['wifi' as const] : []), 'devices', 'ready']
  const [i, setI] = useState(0)
  const [max, setMax] = useState(0)
  const [dir, setDir] = useState<'next' | 'back'>('next')
  const [pw, setPw] = useState(() => ctx.password ?? suggestPassword())
  // Filled in on first arrival at the Wi-Fi page, once the scan has had its say.
  const [ssid, setSsid] = useState<string | null>(ctx.wifi?.ssid ?? null)
  const [pass, setPass] = useState<string | null>(ctx.wifi?.pass ?? null)
  const step = steps[i]
  useEffect(() => {
    if (step !== 'wifi' || ssid !== null) return
    setSsid(ctx.oldWifi?.ssid ?? suggestWifiName(ctx.sc.nearby))
    setPass(ctx.oldWifi?.pass ?? suggestPassword())
  }, [step, ssid, ctx.oldWifi, ctx.sc.nearby])
  const go = (n: number) => { setDir(n < i ? 'back' : 'next'); setI(n); setMax((m) => Math.max(m, n)); scrollTo(0, 0) }
  const next = () => go(Math.min(i + 1, steps.length - 1))

  const title = { check: 'Checking your router', password: 'Admin password', wifi: 'Your Wi-Fi', network: 'Scan your network', devices: 'Your devices', ready: 'Ready' }[step]

  let primary: Action
  let secondary: Action | null = null
  switch (step) {
    case 'check':
      if (ctx.fw === 'available') {
        primary = { label: `Update to ${FW_NEW}`, onClick: ctx.update }
        secondary = { label: 'Not now', onClick: () => { ctx.declineUpdate(); next() } }
      } else {
        const busy = ctx.fw === 'checking' || ctx.fw === 'downloading' || ctx.fw === 'installing'
        primary = { label: ctx.online || ctx.checking ? 'Next' : 'Continue without internet', onClick: next, disabled: busy }
      }
      break
    case 'password':
      primary = { label: 'Next', onClick: () => { ctx.savePassword(pw); next() }, disabled: pw.length < 12 }
      break
    case 'wifi':
      primary = { label: 'Next', onClick: () => { ctx.saveWifi({ ssid: (ssid ?? '').trim(), pass: pass ?? '' }); next() }, disabled: !ssid?.trim() || (pass ?? '').length < 8 }
      // Not offered to a phone on the setup Wi-Fi: it would cut itself off.
      if (ctx.via !== 'wifi') secondary = { label: 'Keep Wi-Fi disabled', onClick: () => { ctx.saveWifi(null); next() } }
      break
    case 'network':
      if (ctx.scan === 'ask' || ctx.scan === 'skipped') {
        primary = { label: 'Scan', onClick: ctx.startScan }
        secondary = { label: 'Skip', onClick: () => { ctx.skipScan(); next() } }
      } else {
        primary = { label: 'Next', onClick: next }
        if (ctx.scan === 'done') secondary = { label: 'Scan again', onClick: ctx.startScan }
      }
      break
    case 'devices':
      primary = { label: 'Next', onClick: next }
      // Scanning again reaches through switches adopted since, and finds what hides behind them.
      if (ctx.scan !== 'scanning') secondary = { label: ctx.scan === 'done' ? 'Scan again' : 'Scan the network', onClick: ctx.startScan }
      break
    case 'ready':
      // Only the password is needed: a router may run without internet, in a lab say.
      primary = { label: ctx.canActivate ? 'Activate' : 'Activate · needs a password', onClick: ctx.activate, disabled: !ctx.canActivate, tone: 'go' }
      break
  }

  return (
    <div className="mx-auto flex w-full max-w-md flex-1 flex-col overflow-x-clip px-5 pt-6">
      <div className="flex h-9 items-center">
        <div className="w-24">{i > 0 && <button onClick={() => go(i - 1)} className="text-sm font-semibold text-blue-600">‹ Back</button>}</div>
        <div className="flex flex-1 justify-center gap-1.5">{steps.map((s, k) => <span key={s} className={cx('h-1.5 w-6 rounded-full', k <= i ? 'bg-blue-600' : 'bg-slate-200')} />)}</div>
        <div className="w-24 text-right">{i < max && <button onClick={() => go(i + 1)} className="text-sm font-semibold text-blue-600">Forward ›</button>}</div>
      </div>
      {/* Keyed by step, so each page slides in from the side it comes from. */}
      <div key={step} className={cx('flex flex-1 flex-col', dir === 'next' ? 'fb-page-next' : 'fb-page-back')}>
      <h1 className="mt-8 text-center text-3xl font-bold">{title}</h1>
      <div className="mt-8 flex-1 pb-8">
        {step === 'check' && <CheckStep ctx={ctx} />}
        {step === 'password' && <PasswordStep ctx={ctx} value={pw} setValue={setPw} />}
        {step === 'wifi' && <WifiStep ctx={ctx} ssid={ssid ?? ''} setSsid={setSsid} pass={pass ?? ''} setPass={setPass} />}
        {step === 'network' && <NetworkStep ctx={ctx} />}
        {step === 'devices' && <KnownDevices ctx={ctx} />}
        {step === 'ready' && <Ready ctx={ctx} />}
      </div>
      </div>
      <div className="sticky bottom-0 -mx-5 bg-slate-50/95 px-5 pt-3 pb-5 backdrop-blur">
        <button disabled={primary.disabled} onClick={primary.onClick}
          className={cx('min-h-14 w-full rounded-2xl text-lg font-bold text-white disabled:bg-slate-300', primary.tone === 'go' ? 'bg-emerald-600 active:bg-emerald-700' : 'bg-blue-600 active:bg-blue-700')}>
          {primary.label}
        </button>
        {secondary && <button onClick={secondary.onClick} className="mt-2 min-h-11 w-full rounded-xl font-semibold text-blue-600 active:bg-blue-50">{secondary.label}</button>}
      </div>
    </div>
  )
}

/** The last page: what was set, then the one-time button. */
function Ready({ ctx }: { ctx: Ctx }) {
  const adopted = Object.values(ctx.units).filter((u) => u.status === 'adopted' && !u.blackhole).length
  const reported = Object.values(ctx.units).filter((u) => u.trusted && !u.blackhole).length
  const others = ctx.known.filter((d) => !d.me)
  const sorted = others.filter((d) => d.groupId !== 'untrusted').length
  const line = (ok: boolean, text: string) => <li className="flex gap-3 py-2"><span className={ok ? 'text-emerald-600' : 'text-slate-300'}>{ok ? '✓' : '–'}</span><span className={ok ? '' : 'text-slate-500'}>{text}</span></li>
  return (
    <ul className="divide-y divide-slate-100">
      {line(ctx.online, ctx.online ? 'Internet' : 'No internet yet')}
      {line(!!ctx.password, 'Admin password')}
      {ctx.hasWifi && line(!!ctx.wifi, ctx.wifi ? `Wi-Fi ${ctx.wifi.ssid}` : 'Wi-Fi disabled')}
      {line(ctx.scan === 'done', ctx.scan === 'done' ? `Network scanned: ${adopted} adopted, ${reported} reported` : 'Network not scanned')}
      {line(sorted > 0, `${sorted} of ${others.length} devices sorted, the rest stay Untrusted`)}
    </ul>
  )
}
