// PROTOTYPE — the first-boot wizard on https://router.local, after the doorway. The owner chose the wizard (variant A);
// the one-page variant B is in the branch history. Order: internet and firmware, admin password, scan the LAN and adopt,
// Wi-Fi (when the box has radios, or the scan brought access points), known devices, Activate. The action bar follows
// docs/design/interaction.md. Back on every page but the first; Forward only returns to pages already visited.
import { useEffect, useState } from 'react'
import { cx } from '../ui'
import { ActionBar, AgentStep, agentName, CheckStep, FW_NEW, KnownDevices, NetworkStep, PasswordStep, WifiStep, type Action, type AgentClient, type Ctx } from './steps'
import { suggestPassword, suggestWifiName } from './world'

type Step = 'check' | 'password' | 'agent' | 'wifi' | 'network' | 'devices' | 'ready'

export function Wizard({ ctx }: { ctx: Ctx }) {
  // The scan comes before the Wi-Fi: access points it adopts or trusts are what give a plain box Wi-Fi at all, and
  // adopting one reads its current name and password, so the Wi-Fi page can offer to keep them.
  // Choosing the AI path adds the link step right after the password, which the consent needs.
  const steps: Step[] = ['check', 'password', ...(ctx.aiChosen ? ['agent' as const] : []), 'network', ...(ctx.hasWifi ? ['wifi' as const] : []), 'devices', 'ready']
  const [i, setI] = useState(0)
  const [max, setMax] = useState(0)
  const [dir, setDir] = useState<'next' | 'back'>('next')
  // The link step: which agent, and whether the owner has asked to see the command yet.
  const [client, setClient] = useState<AgentClient>('claude')
  const [shown, setShown] = useState(false)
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
  // While a link is under way, leaving means cancelling it: Back and Cancel both withdraw it and return to the offer.
  const waiting = step === 'agent' && shown && !ctx.linked.length
  const cancelLink = () => { fetch('/stub/link/cancel', { method: 'POST' }).catch(() => {}); setShown(false) }

  const title = { check: 'Checking your router', password: 'Admin password', agent: shown ? 'Link your AI agent' : 'Set up with an AI agent', wifi: 'Your Wi-Fi', network: 'Scan your network', devices: 'Your devices', ready: 'Ready' }[step]

  // Each step's actions. The action bar orders them: staying on the page above leaving it, the primary first in each.
  let actions: Action[] = []
  switch (step) {
    case 'check':
      if (ctx.fw === 'available') {
        actions = [{ label: `Update to ${FW_NEW}`, primary: true, onClick: ctx.update }, { label: 'Not now', leaves: true, onClick: () => { ctx.declineUpdate(); next() } }]
      } else {
        const busy = ctx.fw === 'checking' || ctx.fw === 'downloading' || ctx.fw === 'installing'
        actions = [{ label: ctx.online || ctx.checking ? 'Next' : 'Continue without internet', primary: true, leaves: true, onClick: () => { ctx.chooseAi(false); next() }, disabled: busy }]
        // The alternative flow, once there is internet, and only on a device that can run an agent.
        if (ctx.canOfferAgent && !busy) actions.push({ label: 'Set up with an AI agent', leaves: true, onClick: () => { ctx.chooseAi(true); next() } })
      }
      break
    case 'password':
      actions = [{ label: 'Next', primary: true, leaves: true, onClick: () => { ctx.savePassword(pw); next() }, disabled: pw.length < 12 }]
      break
    case 'agent':
      // First the offer; the command only when asked for. Then the page notices the link by itself, so the button
      // carries the state.
      // While a link is under way, the only way out is Cancel: it withdraws the router's open link requests and goes
      // back to the offer, where the owner can pick the other agent or go on without one.
      actions = !shown
        ? [
            // Showing the command tells the router to expect this agent, and no other.
            { label: `Link ${agentName(client)}`, primary: true, onClick: () => {
              fetch('/stub/link/start', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ client }) }).catch(() => {})
              setShown(true)
            } },
            // Dropping the AI path removes this step, so the wizard is already on the next one.
            { label: 'Continue without an agent', leaves: true, onClick: () => { setDir('next'); ctx.chooseAi(false) } },
          ]
        : ctx.linked.length
          ? [{ label: 'Next', primary: true, leaves: true, onClick: next }]
          : [
              { label: 'Waiting for the link…', primary: true, leaves: true, disabled: true },
              { label: 'Cancel', onClick: cancelLink },
            ]
      break
    case 'wifi':
      actions = [{ label: 'Next', primary: true, leaves: true, onClick: () => { ctx.saveWifi({ ssid: (ssid ?? '').trim(), pass: pass ?? '' }); next() }, disabled: !ssid?.trim() || (pass ?? '').length < 8 }]
      // Not offered to a phone on the setup Wi-Fi: it would cut itself off.
      if (ctx.via !== 'wifi') actions.push({ label: 'Keep Wi-Fi disabled', leaves: true, onClick: () => { ctx.saveWifi(null); next() } })
      break
    case 'network':
      if (ctx.scan === 'ask' || ctx.scan === 'skipped') {
        actions = [{ label: 'Scan', primary: true, onClick: ctx.startScan }, { label: 'Skip', leaves: true, onClick: () => { ctx.skipScan(); next() } }]
      } else {
        actions = [{ label: 'Next', primary: true, leaves: true, onClick: next }]
        if (ctx.scan === 'done') actions.push({ label: 'Scan again', onClick: ctx.startScan })
      }
      break
    case 'devices':
      actions = [{ label: 'Next', primary: true, leaves: true, onClick: next }]
      // Scanning again reaches through switches adopted since, and finds what hides behind them.
      if (ctx.scan !== 'scanning') actions.push({ label: ctx.scan === 'done' ? 'Scan again' : 'Scan the network', onClick: ctx.startScan })
      break
    case 'ready':
      // Only the password is needed: a router may run without internet, in a lab say.
      actions = [{ label: ctx.canActivate ? 'Activate' : 'Activate · needs a password', primary: true, leaves: true, onClick: ctx.activate, disabled: !ctx.canActivate, tone: 'go' }]
      break
  }

  return (
    <div className="mx-auto flex w-full max-w-md flex-1 flex-col overflow-x-clip px-5 pt-6">
      <div className="flex h-9 items-center">
        <div className="w-24">{i > 0 && <button onClick={() => (waiting ? cancelLink() : go(i - 1))} className="text-sm font-semibold text-blue-600">‹ Back</button>}</div>
        <div className="flex flex-1 justify-center gap-1.5">{steps.map((s, k) => <span key={s} className={cx('h-1.5 w-6 rounded-full', k <= i ? 'bg-blue-600' : 'bg-slate-200')} />)}</div>
        <div className="w-24 text-right">{i < max && !waiting && <button onClick={() => go(i + 1)} className="text-sm font-semibold text-blue-600">Forward ›</button>}</div>
      </div>
      {/* Keyed by step, so each page slides in from the side it comes from. */}
      <div key={step} className={cx('flex flex-1 flex-col', dir === 'next' ? 'fb-page-next' : 'fb-page-back')}>
      <h1 className="mt-8 text-center text-3xl font-bold">{title}</h1>
      <div className="mt-8 flex-1 pb-8">
        {step === 'check' && <CheckStep ctx={ctx} />}
        {step === 'password' && <PasswordStep ctx={ctx} value={pw} setValue={setPw} />}
        {step === 'agent' && <AgentStep ctx={ctx} client={client} setClient={setClient} shown={shown} />}
        {step === 'wifi' && <WifiStep ctx={ctx} ssid={ssid ?? ''} setSsid={setSsid} pass={pass ?? ''} setPass={setPass} />}
        {step === 'network' && <NetworkStep ctx={ctx} />}
        {step === 'devices' && <KnownDevices ctx={ctx} />}
        {step === 'ready' && <Ready ctx={ctx} />}
      </div>
      </div>
      <div className="sticky bottom-0 -mx-5 bg-slate-50/95 px-5 pt-3 pb-5 backdrop-blur">
        <ActionBar actions={actions} />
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
