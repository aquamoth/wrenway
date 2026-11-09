// PROTOTYPE — pieces of our own first-boot pages that every variant reuses: the doorway, the password,
// the internet, what was found on the wire, the household Wi-Fi and the offer to link an AI agent.
import { useState, type ReactNode } from 'react'
import { Btn, Qr, cx } from '../ui'
import { ICON } from '../mock'
import { unitName, type Scenario, type Via } from './world'

export interface Ctx {
  sc: Scenario
  via: Via
  wide: boolean // laptop-width screen
  online: boolean
  checking: boolean
  found: Scenario['found'] // revealed so far
  adopted: string[]
  password: string | null
  savePassword: (p: string) => void
  wifi: { ssid: string; pass: string } | null
  setWifi: (w: { ssid: string; pass: string }) => void
  waiting: { id: string; name: string; type: string }[] // household devices held back until setup is done
  finish: (o?: { computer?: string; agent?: Agent }) => void
}
export type Agent = 'claude' | 'codex'

/** The plain-HTTP page the captive portal shows. One button: claim the box and continue on router.local. */
export function Doorway({ start }: { start: () => void }) {
  return (
    <div className="flex min-h-full flex-col items-center justify-center px-6 py-10 text-center">
      <div className="text-6xl">{ICON.router}</div>
      <h1 className="mt-4 text-2xl font-bold">Set up your router</h1>
      <Btn tone="primary" className="mt-8 min-h-14 w-full max-w-xs text-base" onClick={start}>Start setup</Btn>
      <p className="mt-4 max-w-xs text-sm text-slate-500">Your browser will warn about the router's certificate this once. That is expected.</p>
    </div>
  )
}

/** Set the root account's password: a suggestion to keep, or the owner's own. */
export function PasswordForm({ ctx, suggestion, cta = 'Save password' }: { ctx: Ctx; suggestion: string; cta?: string }) {
  const [own, setOwn] = useState(false)
  const [pw, setPw] = useState('')
  const [show, setShow] = useState(false)
  const value = own ? pw : suggestion
  const ok = value.length >= 12
  return (
    <form onSubmit={(e) => { e.preventDefault(); if (ok) ctx.savePassword(value) }}>
      <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
      {!own ? (
        <div className={cx('flex items-center gap-5', !ctx.wide && 'flex-col')}>
          {ctx.wide && <Qr text={suggestion} className="size-36 shrink-0 rounded-xl bg-white p-1 ring-1 ring-slate-200" />}
          <div className="min-w-0 flex-1 text-center @3xl:text-left">
            <div className="font-mono text-2xl font-semibold break-all tracking-tight">{suggestion}</div>
            <input type="password" name="password" autoComplete="new-password" value={suggestion} readOnly hidden />
            <div className="mt-3 flex justify-center gap-2 @3xl:justify-start">
              <Btn onClick={() => navigator.clipboard?.writeText(suggestion)}>Copy</Btn>
              <Btn tone="ghost" onClick={() => setOwn(true)}>Write my own</Btn>
            </div>
          </div>
        </div>
      ) : (
        <div>
          <div className="flex gap-2">
            <input autoFocus type={show ? 'text' : 'password'} name="password" autoComplete="new-password" value={pw} onChange={(e) => setPw(e.target.value)}
              placeholder="At least 12 characters" className="min-h-12 min-w-0 flex-1 rounded-xl border border-slate-300 px-3 text-lg" />
            <Btn onClick={() => setShow(!show)}>{show ? 'Hide' : 'Show'}</Btn>
          </div>
          <Btn tone="ghost" className="mt-2" onClick={() => { setOwn(false); setPw('') }}>Use the suggestion</Btn>
        </div>
      )}
      <button type="submit" disabled={!ok} className="mt-6 min-h-12 w-full rounded-xl bg-blue-600 font-semibold text-white disabled:opacity-40">{cta}</button>
    </form>
  )
}

/** The appliance's back panel: which port the owner's device uses, and where the modem goes. */
export function Ports({ ctx }: { ctx: Ctx }) {
  const used = ctx.via === 'cable' || ctx.sc.found.length ? 1 : 0
  return (
    <div className="flex justify-center gap-3">
      {Array.from({ length: ctx.sc.ports }, (_, i) => {
        const wan = ctx.online && i === ctx.sc.ports - 1
        const taken = i < used
        return (
          <div key={i} className="flex flex-col items-center gap-1">
            <div className={cx('flex h-10 w-12 items-end justify-center rounded-md border-2 pb-1', wan ? 'border-emerald-500 bg-emerald-50' : taken ? 'border-slate-400 bg-slate-100' : 'animate-pulse border-blue-500 border-dashed bg-blue-50')}>
              <div className="h-3 w-6 rounded-sm bg-slate-700" />
            </div>
            <span className="text-[11px] text-slate-500">{wan ? 'Internet' : taken ? (ctx.via === 'cable' && !ctx.sc.found.length ? 'This laptop' : 'Home') : 'Modem here'}</span>
          </div>
        )
      })}
    </div>
  )
}

export function InternetState({ ctx, compact }: { ctx: Ctx; compact?: boolean }) {
  return (
    <div>
      <div className="flex items-center gap-3">
        <span className="text-3xl">{ICON.internet}</span>
        <span className="flex-1 font-semibold">Internet</span>
        <span className={cx('rounded-full px-3 py-1 text-sm font-semibold', ctx.online ? 'bg-emerald-100 text-emerald-800' : ctx.checking ? 'bg-slate-100 text-slate-600' : 'bg-amber-100 text-amber-900')}>
          {ctx.online ? 'Connected' : ctx.checking ? 'Checking…' : 'Not connected'}
        </span>
      </div>
      {!compact && !ctx.online && <div className="mt-4"><Ports ctx={ctx} /></div>}
    </div>
  )
}

/** What the appliance found on the wire. Adopted units get configured; reported ones only show up. */
export function FoundList({ ctx }: { ctx: Ctx }) {
  const rows: ReactNode[] = [
    <Row key="router" icon={ICON.router} name="This router" right={<Pill tone="green">Ready</Pill>} />,
    ...ctx.found.map((f) => (
      <Row key={f.id} icon={ICON[f.kind]} name={unitName(ctx.sc, f)}
        right={!f.adoptable ? <Pill tone="grey">Reported</Pill> : ctx.adopted.includes(f.id) ? <Pill tone="green">Adopted</Pill> : ctx.password ? <Pill tone="blue">Adopting…</Pill> : <Pill tone="grey">Found</Pill>} />
    )),
  ]
  return (
    <div className="divide-y divide-slate-100">
      {rows}
      <Row icon="📱" name={`${ctx.waiting.length} devices`} right={<Pill tone="amber">Untrusted</Pill>} />
    </div>
  )
}

export function Row({ icon, name, right }: { icon: string; name: string; right?: ReactNode }) {
  return <div className="flex min-h-12 items-center gap-3 py-2"><span className="w-8 text-center text-2xl">{icon}</span><span className="flex-1 font-medium">{name}</span>{right}</div>
}
export function Pill({ tone, children }: { tone: 'green' | 'grey' | 'blue' | 'amber'; children: ReactNode }) {
  const c = { green: 'bg-emerald-100 text-emerald-800', grey: 'bg-slate-100 text-slate-600', blue: 'bg-blue-100 text-blue-800', amber: 'bg-amber-100 text-amber-900' }[tone]
  return <span className={cx('rounded-full px-2.5 py-0.5 text-xs font-semibold', c)}>{children}</span>
}

/** Only on hardware whose access points we adopt: the household Wi-Fi the appliance will put on them. */
export function WifiForm({ ctx, done }: { ctx: Ctx; done?: () => void }) {
  const cur = ctx.wifi ?? ctx.sc.wifiFromAps ?? { ssid: '', pass: '' }
  const [ssid, setSsid] = useState(cur.ssid)
  const [pass, setPass] = useState(cur.pass)
  return (
    <form onSubmit={(e) => { e.preventDefault(); ctx.setWifi({ ssid, pass }); done?.() }}>
      <label className="block text-sm font-medium text-slate-500">Name
        <input value={ssid} onChange={(e) => setSsid(e.target.value)} className="mt-1 block min-h-12 w-full rounded-xl border border-slate-300 px-3 text-lg text-slate-900" />
      </label>
      <label className="mt-3 block text-sm font-medium text-slate-500">Code
        <input value={pass} onChange={(e) => setPass(e.target.value)} className="mt-1 block min-h-12 w-full rounded-xl border border-slate-300 px-3 font-mono text-lg text-slate-900" />
      </label>
      {done && <button type="submit" className="mt-6 min-h-12 w-full rounded-xl bg-blue-600 font-semibold text-white">Next</button>}
    </form>
  )
}

/**
 * The offer to link an AI agent. On a laptop, linking happens right here. On a phone, the agent runs on a computer,
 * and a new computer lands in Untrusted, which never reaches management, so the owner points it out first.
 */
export function AiOffer({ ctx, compact }: { ctx: Ctx; compact?: boolean }) {
  const [agent, setAgent] = useState<Agent | null>(null)
  const [step, setStep] = useState<'offer' | 'pick' | 'command'>('offer')
  const [computer, setComputer] = useState<string | null>(null)
  if (step === 'offer') return (
    <div>
      {!compact && <h2 className="text-2xl font-bold">Link an AI agent?</h2>}
      <p className={cx('text-slate-600', !compact && 'mt-2')}>Continue setup by chatting with Claude Code or Codex, on your own subscription.</p>
      <div className="mt-5 grid grid-cols-2 gap-3">
        {(['claude', 'codex'] as const).map((a) => (
          <button key={a} onClick={() => { setAgent(a); setStep(ctx.via === 'wifi' ? 'pick' : 'command') }} className="flex min-h-20 flex-col items-center justify-center rounded-2xl bg-white font-semibold shadow-sm ring-1 ring-slate-200 active:bg-slate-50">
            <span className="text-2xl">{a === 'claude' ? '✳️' : '◎'}</span>{a === 'claude' ? 'Claude Code' : 'Codex'}
          </button>
        ))}
      </div>
      <Btn tone="ghost" className="mt-3 w-full" onClick={() => ctx.finish()}>Not now</Btn>
    </div>
  )
  if (step === 'pick') return (
    <div>
      <h2 className="text-xl font-bold">Which one is your computer?</h2>
      <p className="mt-1 text-sm text-slate-600">Connect it to your network first. It shows up here.</p>
      <div className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-3 ring-1 ring-slate-200">
        {ctx.waiting.filter((d) => d.type === 'laptop' || d.type === 'desktop' || d.type === 'unknown').map((d) => (
          <button key={d.id} onClick={() => { setComputer(d.id); setStep('command') }} className="flex min-h-14 w-full items-center gap-3 text-left">
            <span className="text-2xl">{ICON[d.type as keyof typeof ICON] ?? '❔'}</span><span className="flex-1 font-medium">{d.name}</span><span className="text-slate-400">›</span>
          </button>
        ))}
      </div>
      <Btn tone="ghost" className="mt-3 w-full" onClick={() => setStep('offer')}>Back</Btn>
    </div>
  )
  const cmd = agent === 'claude'
    ? 'claude mcp add --transport http --scope user router https://router.local/mcp'
    : 'codex mcp add router --url https://router.local/mcp'
  return (
    <div>
      <h2 className="text-xl font-bold">{ctx.via === 'wifi' ? 'On your computer, run' : 'In a terminal, run'}</h2>
      <pre className="mt-3 overflow-x-auto rounded-xl bg-slate-900 p-3 text-sm text-slate-100">{cmd}</pre>
      <p className="mt-3 text-xs text-slate-500">The rest belongs to Prototype: linking an AI agent.</p>
      <Btn tone="primary" className="mt-5 w-full" onClick={() => ctx.finish({ computer: computer ?? undefined, agent: agent! })}>Done</Btn>
      <Btn tone="ghost" className="mt-2 w-full" onClick={() => setStep('offer')}>Back</Btn>
    </div>
  )
}
