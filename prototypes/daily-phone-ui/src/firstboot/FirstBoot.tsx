// PROTOTYPE — Question: how should first boot look and behave, from plugging in a laptop or joining the setup Wi-Fi
// until the root account exists and the owner is offered an AI agent? (Prototype: the first-boot journey)
// Plan: one journey per hardware situation, side by side if asked (?hw=plain|complete|both), from a phone on the setup
// Wi-Fi or a laptop on a cable (?via=wifi|cable), in three structurally different variants (?variant=A|B|C).
// The journey ends in the daily UI (variant A of Prototype: the daily phone UI) on a fresh install. Mock data only.
import { useEffect, useMemo, useRef, useState } from 'react'
import { StoreProvider, useStore } from '../store'
import VariantA from '../variants/A'
import { cx } from '../ui'
import { Browser, CaptiveSheet, CertWarning, Device, LaptopDesktop, PhoneWifiList, doorwayUrl } from './chrome'
import { AiOffer, Doorway, type Agent, type Ctx } from './steps'
import { SetupA, SetupB, SetupC, VARIANTS } from './variants'
import { SCENARIOS, freshInstall, suggestPassword, type Hw, type Via } from './world'

type Stage = 'os' | 'doorway' | 'warning' | 'setup' | 'daily'

export interface World { variant: string; hw: Hw | 'both'; via: Via; modem: boolean; run: number }

export default function FirstBoot() {
  const [w, setW] = useWorld()
  const [vw, setVw] = useState(window.innerWidth)
  useEffect(() => { const h = () => setVw(window.innerWidth); window.addEventListener('resize', h); return () => window.removeEventListener('resize', h) }, [])
  const hws: Hw[] = w.hw === 'both' ? ['plain', 'complete'] : [w.hw]
  const framed = w.hw === 'both' || vw >= (w.via === 'wifi' ? 640 : 1100)
  const zoom = w.via === 'cable' ? Math.min(1, (vw - 48 - (hws.length - 1) * 24) / hws.length / 1050) : undefined
  return (
    <div className={cx(framed && 'min-h-dvh bg-slate-300 px-6 pt-6 pb-40')}>
      <div className={cx(framed && 'flex flex-wrap items-start justify-center gap-6')}>
        {hws.map((hw) => (
          <div key={`${hw}-${w.via}-${w.variant}-${w.run}`}>
            {framed && <div className="mx-auto mb-2 max-w-sm text-center text-sm font-semibold text-slate-700">{SCENARIOS[hw].title}<div className="text-xs font-normal text-slate-600">{SCENARIOS[hw].blurb}</div></div>}
            <Device via={w.via} framed={framed} zoom={zoom}><Journey hw={hw} w={w} /></Device>
          </div>
        ))}
      </div>
      {import.meta.env.DEV && <Bar w={w} set={setW} />}
    </div>
  )
}

function Journey({ hw, w }: { hw: Hw; w: World }) {
  const sc = SCENARIOS[hw]
  const [stage, setStage] = useState<Stage>('os')
  const [password, setPassword] = useState<string | null>(null)
  const [wifi, setWifi] = useState<{ ssid: string; pass: string } | null>(null)
  const [openedAt, setOpenedAt] = useState<number | null>(null)
  const [savedAt, setSavedAt] = useState<number | null>(null)
  const [modemAt, setModemAt] = useState<number | null>(w.modem ? Date.now() - 10_000 : null)
  const [done, setDone] = useState<{ computer?: string; agent?: Agent } | null>(null)
  const [, tick] = useState(0)
  const suggestion = useMemo(suggestPassword, [])
  const first = useRef(true)
  useEffect(() => { if (first.current) { first.current = false; return } setModemAt(w.modem ? Date.now() : null) }, [w.modem])
  useEffect(() => { const iv = setInterval(() => tick((n) => n + 1), 400); return () => clearInterval(iv) }, [])

  const now = Date.now()
  const online = modemAt !== null && now - modemAt > 2500
  const found = openedAt ? sc.found.filter((_, i) => now - openedAt > 900 * (i + 1)) : []
  // Adoption starts once the root account exists. The unit the owner's own device hangs off goes last.
  const order = [...sc.found.filter((f) => f.adoptable)].sort((a, b) => (w.via === 'cable' ? Number(a.id === 'sw1') - Number(b.id === 'sw1') : 0))
  const adopted = savedAt ? order.filter((_, i) => now - savedAt > 1800 * (i + 1)).map((f) => f.id) : []
  const waiting = password ? sc.household.map(([name, type], i) => ({ id: `h${i}`, name, type })).reverse() : []

  const ctx: Ctx = {
    sc, via: w.via, wide: w.via === 'cable', online, checking: modemAt !== null && !online, found, adopted, password, wifi, setWifi, waiting,
    savePassword: (p) => { setPassword(p); setSavedAt(Date.now()); if (w.variant === 'C') setStage('daily') },
    finish: (o) => { setDone(o ?? {}); setStage('daily') },
  }

  if (stage === 'os') return w.via === 'wifi' ? <PhoneWifiList join={() => setStage('doorway')} /> : <LaptopDesktop open={() => setStage('doorway')} />
  if (stage === 'doorway') {
    const page = <Doorway start={() => { setStage('warning') }} />
    return w.via === 'wifi' ? <CaptiveSheet>{page}</CaptiveSheet> : <Browser url={doorwayUrl} secure="http" via={w.via}>{page}</Browser>
  }
  if (stage === 'warning') return <Browser url="https://router.local" secure="warn" via={w.via}><CertWarning proceed={() => { setStage('setup'); setOpenedAt(Date.now()) }} /></Browser>
  if (stage === 'setup') {
    const S = { A: SetupA, B: SetupB, C: SetupC }[w.variant] ?? SetupA
    return <Browser url="https://router.local/setup" secure="warn" via={w.via}><S ctx={ctx} suggestion={suggestion} /></Browser>
  }
  return (
    <Browser url="https://router.local" secure="warn" via={w.via}>
      <Daily ctx={ctx} offer={w.variant === 'C' && !done} done={done} online={online} />
    </Browser>
  )
}

/** The daily UI on a fresh install. Variant C shows the AI offer on top of Home. */
function Daily({ ctx, offer, done, online }: { ctx: Ctx; offer: boolean; done: { computer?: string } | null; online: boolean }) {
  const init = () => {
    const s = freshInstall(ctx.sc, ctx.via, { online, adopted: ctx.adopted })
    if (done?.computer) s.devices = s.devices.map((d) => (d.id === done.computer ? { ...d, groupId: 'trusted', untrustedSince: undefined } : d))
    return s
  }
  return (
    <StoreProvider init={init}>
      <SyncInternet online={online} />
      <VariantA />
      {offer && (
        <div className="fixed inset-0 z-40 flex items-end justify-center bg-black/40 @3xl:items-center">
          <div className="w-full rounded-t-3xl bg-slate-50 p-5 pb-8 @3xl:max-w-lg @3xl:rounded-3xl"><AiOffer ctx={ctx} /></div>
        </div>
      )}
    </StoreProvider>
  )
}

/** Keeps the daily UI's internet node in step with the modem toggle. */
function SyncInternet({ online }: { online: boolean }) {
  const { s, d } = useStore()
  useEffect(() => {
    const n = s.nodes.find((x) => x.kind === 'internet')!
    if (n.online !== online) d({ t: 'load', state: { ...s, nodes: s.nodes.map((x) => (x.kind === 'internet' ? { ...x, online, offlineSince: online ? undefined : s.now } : x)) } })
  }, [online, s, d])
  return null
}

// ---------- the prototype's own controls ----------
function useWorld() {
  const read = (): World => {
    const p = new URLSearchParams(location.search)
    const variant = (p.get('variant') ?? 'A').toUpperCase()
    const hw = (p.get('hw') ?? 'both') as World['hw']
    return { variant: VARIANTS.some((v) => v.key === variant) ? variant : 'A', hw: ['plain', 'complete', 'both'].includes(hw) ? hw : 'both', via: p.get('via') === 'cable' ? 'cable' : 'wifi', modem: p.get('modem') !== 'off', run: 0 }
  }
  const [w, setW] = useState(read)
  const set = (patch: Partial<World>) => {
    const n = { ...w, ...patch }
    const u = new URL(location.href)
    u.searchParams.set('variant', n.variant); u.searchParams.set('hw', n.hw); u.searchParams.set('via', n.via); u.searchParams.set('modem', n.modem ? 'on' : 'off')
    history.replaceState(null, '', u)
    setW(n)
  }
  return [w, set] as const
}

function Bar({ w, set }: { w: World; set: (p: Partial<World>) => void }) {
  const [min, setMin] = useState(false)
  const i = VARIANTS.findIndex((v) => v.key === w.variant)
  const step = (n: number) => set({ variant: VARIANTS[(i + n + VARIANTS.length) % VARIANTS.length].key, run: w.run + 1 })
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      if ((e.target as HTMLElement).closest('input, textarea, select, [contenteditable]')) return
      if (e.key === 'ArrowLeft') step(-1)
      if (e.key === 'ArrowRight') step(1)
    }
    window.addEventListener('keydown', h)
    return () => window.removeEventListener('keydown', h)
  })
  if (min) return <button onClick={() => setMin(false)} className="fixed right-3 bottom-3 z-[60] rounded-full bg-fuchsia-600 px-3 py-2 text-xs font-bold text-white shadow-xl">{w.variant} ▴</button>
  const seg = <T extends string>(opts: [T, string][], cur: T, on: (v: T) => void) => (
    <div className="flex overflow-hidden rounded-lg bg-white/15">
      {opts.map(([v, l]) => <button key={v} onClick={() => on(v)} className={cx('px-2 py-1.5 font-semibold', cur === v && 'bg-white text-fuchsia-700')}>{l}</button>)}
    </div>
  )
  return (
    <div className="fixed inset-x-0 bottom-3 z-[60] flex justify-center px-2">
      <div className="w-full max-w-xl rounded-2xl bg-fuchsia-700 p-2 text-white shadow-2xl ring-2 ring-fuchsia-300">
        <div className="flex items-center gap-1">
          <button onClick={() => step(-1)} className="size-9 rounded-lg bg-white/15 text-lg">‹</button>
          <div className="min-w-0 flex-1 truncate text-center text-xs font-semibold">{w.variant} — {VARIANTS[i].name}</div>
          <button onClick={() => step(1)} className="size-9 rounded-lg bg-white/15 text-lg">›</button>
          <button onClick={() => set({ run: w.run + 1 })} className="h-9 rounded-lg bg-white/15 px-2 text-xs font-semibold">↺ Restart</button>
          <button onClick={() => setMin(true)} className="size-9 rounded-lg bg-white/15 text-xs">▾</button>
        </div>
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-[11px]">
          {seg([['plain', 'Plain'], ['complete', 'Complete'], ['both', 'Both']], w.hw, (hw) => set({ hw, run: w.run + 1 }))}
          {seg([['wifi', 'Phone, setup Wi-Fi'], ['cable', 'Laptop, cable']], w.via, (via) => set({ via, run: w.run + 1 }))}
          {seg([['on', 'Modem in'], ['off', 'Modem out']], w.modem ? 'on' : 'off', (m) => set({ modem: m === 'on' }))}
        </div>
      </div>
    </div>
  )
}
