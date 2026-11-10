// PROTOTYPE — two structurally different first-boot journeys on https://router.local, after the doorway. Both follow
// the grilled order: internet and firmware, password, Wi-Fi (when there is Wi-Fi), known devices, scan and adopt, Activate.
// Activate is allowed as soon as there is a password and internet; everything after the password can be skipped.
//   A: a wizard, one step per screen.
//   B: one page that unlocks as it goes, with Activate always at hand.
import { useState, type ReactNode } from 'react'
import { Btn, Card, cx } from '../ui'
import { ActivateButton, CheckStep, KnownDevices, NetworkStep, PasswordForm, WifiForm, type Ctx } from './steps'

export const VARIANTS = [
  { key: 'A', name: 'Wizard, one step per screen' },
  { key: 'B', name: 'One page that unlocks' },
] as const

const busy = (ctx: Ctx) => ctx.fw === 'available' || ctx.fw === 'downloading' || ctx.fw === 'installing' || ctx.fw === 'checking'

// ---------- A ----------
type StepA = 'check' | 'password' | 'wifi' | 'devices' | 'network' | 'ready'
export function SetupA({ ctx, suggestion }: { ctx: Ctx; suggestion: string }) {
  const steps: StepA[] = ['check', 'password', ...(ctx.hasWifi ? ['wifi' as const] : []), 'devices', 'network', 'ready']
  const [i, setI] = useState(0)
  const step = steps[i]
  const next = () => setI(Math.min(i + 1, steps.length - 1))
  const title = { check: 'Checking your router', password: 'Choose a password', wifi: 'Your Wi-Fi', devices: 'Your devices', network: 'Switches and access points', ready: 'Ready' }[step]
  const after = i > steps.indexOf('password')
  return (
    <div className="mx-auto w-full max-w-md px-5 pt-6 pb-40">
      <div className="flex h-9 items-center">
        <div className="w-20">{after && step !== 'ready' && <button onClick={() => setI(i - 1)} className="text-sm font-semibold text-blue-600">‹ Back</button>}</div>
        <div className="flex flex-1 justify-center gap-1.5">{steps.map((s, k) => <span key={s} className={cx('h-1.5 w-6 rounded-full', k <= i ? 'bg-blue-600' : 'bg-slate-200')} />)}</div>
        <div className="w-20 text-right">{after && step !== 'ready' && ctx.canActivate && <button onClick={() => setI(steps.length - 1)} className="text-sm font-semibold text-emerald-700">Activate ›</button>}</div>
      </div>
      <h1 className="mt-8 text-center text-3xl font-bold">{title}</h1>
      <div className="mt-8">
        {step === 'check' && (
          <>
            <CheckStep ctx={ctx} />
            {!busy(ctx) && <Btn tone={ctx.online ? 'primary' : 'ghost'} className="mt-8 w-full" onClick={next}>{ctx.online || ctx.checking ? 'Next' : 'Continue without internet'}</Btn>}
          </>
        )}
        {step === 'password' && <PasswordForm ctx={{ ...ctx, savePassword: (p) => { ctx.savePassword(p); next() } }} suggestion={suggestion} cta="Next" />}
        {step === 'wifi' && (
          <>
            <WifiForm ctx={{ ...ctx, saveWifi: (w) => { ctx.saveWifi(w); next() } }} cta="Next" />
            <Btn tone="ghost" className="mt-2 w-full" onClick={next}>Skip</Btn>
          </>
        )}
        {step === 'devices' && (<><KnownDevices ctx={ctx} /><Btn tone="primary" className="mt-8 w-full" onClick={next}>Next</Btn></>)}
        {step === 'network' && (<><NetworkStep ctx={ctx} />{ctx.scan !== 'ask' && <Btn tone="primary" className="mt-8 w-full" onClick={next}>Next</Btn>}</>)}
        {step === 'ready' && <Ready ctx={ctx} />}
      </div>
    </div>
  )
}

/** The last wizard step: what was set, then the one-time button. */
function Ready({ ctx }: { ctx: Ctx }) {
  const adopted = Object.values(ctx.adoption).filter((v) => v === 'adopted').length
  const sorted = ctx.known.filter((d) => !d.me && d.groupId !== 'untrusted').length
  const line = (ok: boolean, text: ReactNode) => <li className="flex gap-3 py-2"><span className={ok ? 'text-emerald-600' : 'text-slate-300'}>{ok ? '✓' : '–'}</span><span className={ok ? '' : 'text-slate-500'}>{text}</span></li>
  return (
    <>
      <ul className="divide-y divide-slate-100">
        {line(ctx.online, ctx.online ? 'Internet' : 'No internet yet')}
        {line(!!ctx.password, 'Password')}
        {ctx.hasWifi && line(!!ctx.wifi, ctx.wifi ? `Wi-Fi ${ctx.wifi.ssid}` : 'No Wi-Fi')}
        {line(sorted > 0, `${sorted} of ${ctx.known.length - 1} devices sorted, the rest stay Untrusted`)}
        {line(adopted > 0, `${adopted} adopted`)}
      </ul>
      <ActivateButton ctx={ctx} className="mt-8" />
    </>
  )
}

// ---------- B ----------
export function SetupB({ ctx, suggestion }: { ctx: Ctx; suggestion: string }) {
  const locked = !ctx.password
  const [wifiEdit, setWifiEdit] = useState(false)
  const card = (title: string, body: ReactNode, dim = locked) => (
    <Card className={cx('mt-4', dim && 'pointer-events-none opacity-40')}>
      <h2 className="mb-3 text-xs font-bold tracking-wide text-slate-500 uppercase">{title}</h2>{body}
    </Card>
  )
  return (
    <div className="min-h-dvh bg-slate-100">
      <div className={cx('mx-auto w-full px-5 pt-8 pb-48', ctx.wide ? 'max-w-4xl' : 'max-w-md')}>
        <h1 className="text-3xl font-bold">Set up your router</h1>
        <div className="@3xl:grid @3xl:grid-cols-2 @3xl:gap-4">
          <div>
            {card('Internet and firmware', <CheckStep ctx={ctx} />, false)}
            {card('Password', ctx.password ? <div className="font-semibold text-emerald-700">✓ Saved</div> : <PasswordForm ctx={ctx} suggestion={suggestion} />, false)}
            {ctx.hasWifi && card('Wi-Fi', ctx.wifi && !wifiEdit
              ? <div className="flex items-center gap-3"><div className="flex-1"><div className="font-semibold">{ctx.wifi.ssid}</div><div className="font-mono text-sm text-slate-500">{ctx.wifi.pass}</div></div><Btn tone="ghost" onClick={() => setWifiEdit(true)}>Change</Btn></div>
              : <WifiForm ctx={{ ...ctx, saveWifi: (w) => { ctx.saveWifi(w); setWifiEdit(false) } }} />)}
          </div>
          <div>
            {card('Devices', <KnownDevices ctx={ctx} />)}
            {card('Switches and access points', <NetworkStep ctx={ctx} />)}
          </div>
        </div>
      </div>
      <div className="fixed inset-x-0 bottom-0 z-30 border-t border-slate-200 bg-white/95 px-5 py-3 backdrop-blur">
        <div className={cx('mx-auto', ctx.wide ? 'max-w-4xl' : 'max-w-md')}><ActivateButton ctx={ctx} /></div>
      </div>
    </div>
  )
}
