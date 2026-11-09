// PROTOTYPE — three structurally different first-boot journeys on https://router.local, after the doorway and the
// certificate warning. All start by setting the password (a standing requirement) and end at the offer to link an AI agent.
//   A: a wizard, one decision per screen.
//   B: one live page that fills in as the appliance finds things.
//   C: the password only, then straight into the daily app with the offer on top.
import { useState } from 'react'
import { Btn, Card, cx } from '../ui'
import { AiOffer, FoundList, InternetState, PasswordForm, Ports, WifiForm, type Ctx } from './steps'

export const VARIANTS = [
  { key: 'A', name: 'Wizard, one step per screen' },
  { key: 'B', name: 'One live page' },
  { key: 'C', name: 'Password, then the app' },
] as const

const Shell = ({ children, wide }: { children: React.ReactNode; wide?: boolean }) => (
  <div className={cx('mx-auto w-full px-5 py-8', wide ? 'max-w-3xl' : 'max-w-md')}>{children}</div>
)

// ---------- A ----------
type StepA = 'password' | 'internet' | 'wifi' | 'network' | 'ai'
export function SetupA({ ctx, suggestion }: { ctx: Ctx; suggestion: string }) {
  const steps: StepA[] = ['password', 'internet', ...(ctx.sc.wifiFromAps ? ['wifi' as const] : []), 'network', 'ai']
  const [i, setI] = useState(0)
  const step = steps[i]
  const next = () => setI(Math.min(i + 1, steps.length - 1))
  const title = { password: 'Choose a password', internet: 'Internet', wifi: 'Your Wi-Fi', network: 'Your network', ai: 'Link an AI agent?' }[step]
  return (
    <Shell>
      <div className="flex justify-center gap-1.5">{steps.map((s, k) => <span key={s} className={cx('h-1.5 w-8 rounded-full', k <= i ? 'bg-blue-600' : 'bg-slate-200')} />)}</div>
      {step !== 'ai' && <h1 className="mt-8 text-center text-3xl font-bold">{title}</h1>}
      <div className="mt-8">
        {step === 'password' && <PasswordForm ctx={{ ...ctx, savePassword: (p) => { ctx.savePassword(p); next() } }} suggestion={suggestion} cta="Next" />}
        {step === 'internet' && (
          <>
            <InternetState ctx={ctx} />
            <Btn tone={ctx.online ? 'primary' : 'ghost'} className="mt-8 w-full" onClick={next}>{ctx.online ? 'Next' : 'Continue without internet'}</Btn>
          </>
        )}
        {step === 'wifi' && <WifiForm ctx={ctx} done={next} />}
        {step === 'network' && (<><FoundList ctx={ctx} /><Btn tone="primary" className="mt-8 w-full" onClick={next}>Next</Btn></>)}
        {step === 'ai' && <AiOffer ctx={ctx} />}
      </div>
    </Shell>
  )
}

// ---------- B ----------
export function SetupB({ ctx, suggestion }: { ctx: Ctx; suggestion: string }) {
  const locked = !ctx.password
  const card = (title: string, body: React.ReactNode, dim = locked) => (
    <Card className={cx('mt-4', dim && 'pointer-events-none opacity-40')}>
      <h2 className="mb-3 text-xs font-bold tracking-wide text-slate-500 uppercase">{title}</h2>{body}
    </Card>
  )
  return (
    <div className="min-h-full bg-slate-100">
      <Shell wide={ctx.wide}>
        <h1 className="text-3xl font-bold">Set up your router</h1>
        <div className="@3xl:grid @3xl:grid-cols-2 @3xl:gap-4">
          <div>
            {card('Password', ctx.password ? <div className="font-semibold text-emerald-700">✓ Saved on this device</div> : <PasswordForm ctx={ctx} suggestion={suggestion} />, false)}
            {ctx.sc.wifiFromAps && card('Wi-Fi', <WifiForm ctx={ctx} />)}
          </div>
          <div>
            {card('Internet', <InternetState ctx={ctx} />, false)}
            {card('Network', <FoundList ctx={ctx} />, false)}
          </div>
        </div>
        {card('Next', <AiOffer ctx={ctx} compact />)}
      </Shell>
    </div>
  )
}

// ---------- C ----------
export function SetupC({ ctx, suggestion }: { ctx: Ctx; suggestion: string }) {
  return (
    <Shell>
      <h1 className="mt-6 text-center text-3xl font-bold">Choose a password</h1>
      <div className="mt-8"><PasswordForm ctx={ctx} suggestion={suggestion} cta="Continue" /></div>
      {!ctx.online && <div className="mt-10 rounded-2xl bg-amber-50 p-4"><InternetState ctx={ctx} compact /><div className="mt-3"><Ports ctx={ctx} /></div></div>}
    </Shell>
  )
}
