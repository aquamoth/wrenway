// PROTOTYPE — Question: how should first boot look and behave, from plugging in a laptop or joining the setup Wi-Fi
// until the owner activates the router? (Prototype: the first-boot journey)
// Only our own pages, full viewport, one hardware setup at a time (?hw=plain|radio|complete). The owner chose the wizard.
// Resize the browser to see phone and desktop widths. The prototype bar simulates world facts only: the hardware, how the
// owner's device is attached, the WAN cable (works, no internet, missing), newer firmware, and the phone rejoining after
// a Wi-Fi rename. Until Activate, every device gets an address but nothing is routed. Activate lands in the daily UI
// (variant A of Prototype: the daily phone UI). Mock data only.
import { useEffect, useRef, useState } from 'react'
import { StoreProvider, useStore } from '../store'
import VariantA from '../variants/A'
import { cx } from '../ui'
import { WIFI } from '../mock'
import { Consent, Doorway, Rejoin, Restarting, TakeOver, type Ctx, type Fw, type FwWorld, type Scan, type Unit, type Wan } from './steps'
import { Wizard } from './variants'
import { SCENARIOS, freshInstall, unitName, type Hw, type Known, type Via } from './world'

const WIFI0 = { ...WIFI }

type Stage = 'doorway' | 'setup' | 'daily'

export interface World { hw: Hw; via: Via; wan: Wan; fw: FwWorld; run: number }

export default function FirstBoot() {
  const [w, setW] = useWorld()
  // The CLI opens the router's /authorize in the browser, which hands over to this page's consent route.
  const q = new URLSearchParams(location.search)
  if (q.get('consent')) return <div className="@container flex min-h-dvh flex-col"><Consent id={q.get('consent')!} client={q.get('client') ?? 'An AI agent'} wrong={q.has('wrong')} /></div>
  return (
    <div className="@container flex min-h-dvh flex-col">
      {import.meta.env.DEV && <Bar w={w} set={setW} />}
      <Journey key={`${w.hw}-${w.via}-${w.run}`} w={w} />
    </div>
  )
}

function useWide() {
  const q = '(min-width: 768px)'
  const [wide, setWide] = useState(() => matchMedia(q).matches)
  useEffect(() => { const m = matchMedia(q); const h = () => setWide(m.matches); m.addEventListener('change', h); return () => m.removeEventListener('change', h) }, [])
  return wide
}

/** The AI link needs a terminal, so only a computer gets the offer. A phone on the setup Wi-Fi never does. */
function isComputer(w: World) {
  return w.via !== 'wifi' && !/Mobi|Android|iPhone|iPad/i.test(navigator.userAgent)
}

/** Agents the router has linked, polled from the stub while the AI path is chosen. */
function useLinked(on: boolean) {
  const [linked, setLinked] = useState<string[]>([])
  useEffect(() => {
    if (!on) return
    const poll = () => fetch('/stub/link/status').then((r) => r.json()).then((j) => setLinked(j.grants.map((g: { client: string }) => g.client))).catch(() => {})
    poll()
    const iv = setInterval(poll, 1500)
    return () => clearInterval(iv)
  }, [on])
  return linked
}

const ARRIVE_MS = 700 // one household device asks for an address this often
const REVEAL_MS = 800 // the scan finds one unit this often
const ADOPT_MS = 2500

function Journey({ w }: { w: World }) {
  const sc = SCENARIOS[w.hw]
  const wide = useWide()
  const [stage, setStage] = useState<Stage>('doorway')
  const [openedAt, setOpenedAt] = useState<number | null>(null)
  const [wanAt, setWanAt] = useState<number | null>(w.wan === 'on' ? Date.now() - 10_000 : null)
  const [fwChoice, setFwChoice] = useState<'declined' | number | null>(null)
  const [password, setPassword] = useState<string | null>(null)
  const [wifi, setWifi] = useState<{ ssid: string; pass: string } | null>(null)
  const [wifiAt, setWifiAt] = useState<number | null>(null)
  const [rejoin, setRejoin] = useState(false)
  const [edits, setEdits] = useState<Record<string, Partial<Known>>>({})
  const [scans, setScans] = useState<{ at: number; through: string[] }[] | 'skipped'>([]) // `through`: units adopted when it started
  const [adoptAt, setAdoptAt] = useState<Record<string, number>>({})
  const [verifyAt, setVerifyAt] = useState<Record<string, number>>({})
  const [holed, setHoled] = useState<string[]>([])
  const [trusted, setTrusted] = useState<string[]>([])
  const [names, setNames] = useState<Record<string, string>>({})
  const [aiChosen, setAiChosen] = useState(false)
  const linked = useLinked(aiChosen)
  const [dev, setDev] = useState<0 | 1>(0) // which device holds setup: the first, or a second that took over
  const [knock, setKnock] = useState(false) // a second device has opened router.local
  useEffect(() => { const h = () => setKnock(true); addEventListener('second-device', h); return () => removeEventListener('second-device', h) }, [])
  const [, tick] = useState(0)
  const prevWan = useRef(w.wan) // a ref, not a first-run flag: StrictMode runs effects twice
  useEffect(() => { if (prevWan.current === w.wan) return; prevWan.current = w.wan; setWanAt(w.wan === 'on' ? Date.now() : null) }, [w.wan])
  useEffect(() => { const iv = setInterval(() => tick((n) => n + 1), 200); return () => clearInterval(iv) }, [])

  const now = Date.now()
  const onlineAt = wanAt === null ? null : wanAt + 2500
  const online = onlineAt !== null && now > onlineAt

  // Firmware: checked once online and the page is open. An accepted update downloads, installs to the other slot, restarts.
  let fw: Fw = 'hidden'
  let fwProgress = 0
  if (typeof fwChoice === 'number') {
    const t = now - fwChoice
    fw = t < 4000 ? 'downloading' : t < 6000 ? 'installing' : t < 10_000 ? 'restarting' : 'updated'
    fwProgress = Math.min(1, t / 4000)
  } else if (online && openedAt) {
    fw = now < Math.max(openedAt, onlineAt!) + 1500 ? 'checking' : w.fw === 'current' ? 'current' : fwChoice === 'declined' ? 'declined' : 'available'
  }

  // DHCP serves everyone from the start; nothing is routed. On the box with Wi-Fi, wireless devices arrive once the Wi-Fi is up.
  const firstIsPhone = w.via === 'wifi'
  const isPhone = dev === 0 ? firstIsPhone : !firstIsPhone
  const me: Known = { id: 'me', name: isPhone ? 'This phone' : 'This laptop', type: isPhone ? 'phone' : 'laptop', groupId: 'home', me: true }
  // After a takeover the first device stays in Home, logged out.
  const prev: Known[] = dev === 1 ? [{ id: 'prev', name: firstIsPhone ? 'Phone' : 'Laptop', type: firstIsPhone ? 'phone' : 'laptop', groupId: 'home' }] : []
  const arriveFrom = sc.radios ? wifiAt : openedAt
  const arrived = arriveFrom ? sc.household.slice(0, Math.max(0, Math.floor((now - arriveFrom) / ARRIVE_MS))) : []

  // Each scan reveals units one by one; what any scan found stays found.
  const scanTime = Math.max(2000, REVEAL_MS * (sc.found.length + 1))
  const list = scans === 'skipped' ? [] : scans
  const last = list.at(-1)
  const scan: Scan = scans === 'skipped' ? 'skipped' : !last ? 'ask' : now - last.at > scanTime ? 'done' : 'scanning'
  const found = sc.found.filter((_, i) => list.some((x) => now - x.at > REVEAL_MS * (i + 1)))
  // Devices with fixed addresses never ask DHCP; only a finished scan finds them, some only through a unit adopted before it.
  const done = list.filter((x) => now - x.at > scanTime)
  const scanned = sc.scanFinds.flatMap(([name, type, behind], i): Known[] =>
    done.some((x) => !behind || x.through.includes(behind)) ? [{ id: `s${i}`, name, type, groupId: 'untrusted' }] : [])
  const known = [me, ...prev, ...arrived.map(([name, type], i): Known => ({ id: `h${i}`, name, type, groupId: 'untrusted' })), ...scanned].map((d) => ({ ...d, ...edits[d.id] }))
  const units: Record<string, Unit> = Object.fromEntries(sc.found.map((f) => {
    const a = adoptAt[f.id], v = verifyAt[f.id]
    const status = a ? (now - a > ADOPT_MS ? 'adopted' : 'adopting') : v ? (now - v > 2000 ? 'verified' : 'verifying') : 'new'
    return [f.id, { status, trusted: trusted.includes(f.id), blackhole: holed.includes(f.id), name: names[f.id] ?? unitName(sc, f) }]
  }))
  const adopted = sc.found.filter((f) => units[f.id].status === 'adopted').map((f) => f.id)
  // Wi-Fi to configure: radios of its own, or access points the scan adopted or trusted. Once there, the page stays.
  const apsInUse = sc.found.filter((f) => f.kind === 'ap' && !units[f.id].blackhole && (units[f.id].status === 'adopted' || units[f.id].trusted))
  const wifiSeen = useRef(false)
  if (sc.radios || apsInUse.length) wifiSeen.current = true
  const hasWifi = wifiSeen.current
  // Adopting an access point reads its Wi-Fi before replacing its other settings.
  const oldWifi = sc.wifiFromAps && apsInUse.some((f) => units[f.id].status === 'adopted') ? sc.wifiFromAps : null

  const ctx: Ctx = {
    sc, via: w.via, wide, wan: w.wan, online, checking: wanAt !== null && !online,
    fw, fwKind: w.fw, fwProgress, update: () => setFwChoice(Date.now()), declineUpdate: () => setFwChoice('declined'),
    password,
    savePassword: (p) => {
      setPassword(p)
      // The stub checks the consent page against it. On the real router this is the root account.
      fetch('/stub/prototype/password', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ password: p }) }).catch(() => {})
    },
    hasWifi, oldWifi, wifi,
    saveWifi: (x) => {
      // A phone on the setup Wi-Fi drops off whenever the name or password changes.
      if (x && w.via === 'wifi' && (x.ssid !== wifi?.ssid || x.pass !== wifi?.pass)) setRejoin(true)
      setWifi(x); if (x) setWifiAt((t) => t ?? Date.now())
    },
    known, editKnown: (id, p) => setEdits((e) => ({ ...e, [id]: { ...e[id], ...p } })),
    scan, startScan: () => setScans((l) => [...(l === 'skipped' ? [] : l), { at: Date.now(), through: adopted }]), skipScan: () => setScans((l) => (l === 'skipped' || !l.length ? 'skipped' : l)),
    found, units,
    adopt: (id) => setAdoptAt((a) => ({ ...a, [id]: Date.now() })),
    verify: (id) => setVerifyAt((a) => ({ ...a, [id]: Date.now() })),
    trust: (id) => setTrusted((t) => [...t, id]),
    setBlackhole: (id, on) => setHoled((h) => (on ? [...h, id] : h.filter((x) => x !== id))),
    renameUnit: (id, name) => setNames((n) => ({ ...n, [id]: name })),
    canOfferAgent: online && isComputer(w),
    aiChosen,
    chooseAi: setAiChosen,
    linked,
    canActivate: !!password,
    activate: () => setStage('daily'),
  }

  if (stage === 'doorway') return <Doorway start={() => { setStage('setup'); setOpenedAt(Date.now()) }} />
  if (stage === 'daily') return <Daily ctx={ctx} adopted={adopted} />
  return (
    <>
      <Wizard key={dev} ctx={ctx} />
      {/* Overlays keep the setup page mounted underneath, so it carries on where it was. */}
      {knock && (
        <div className="fb-fade-in fixed inset-0 z-50 overflow-y-auto bg-slate-50">
          <TakeOver holder={me.name.replace('This ', 'Your ')} password={password} take={() => { setDev(dev === 0 ? 1 : 0); setKnock(false); scrollTo(0, 0) }} cancel={() => setKnock(false)} />
        </div>
      )}
      {fw === 'restarting' && <div className="fb-fade-in fixed inset-0 z-40 bg-slate-50"><Restarting /></div>}
      {rejoin && wifi && (
        <div className="fb-fade-in fixed inset-0 z-40 overflow-y-auto bg-slate-50">
          <Rejoin wifi={wifi} />
          {import.meta.env.DEV && (
            <button onClick={() => setRejoin(false)} className="fixed inset-x-4 bottom-4 z-[60] mx-auto max-w-sm rounded-2xl bg-fuchsia-700 px-4 py-3 text-sm font-bold text-white shadow-2xl ring-2 ring-fuchsia-300">
              ▶ Phone joins {wifi.ssid} and reopens router.local
            </button>
          )}
        </div>
      )}
    </>
  )
}

/** The daily UI right after Activate. */
function Daily({ ctx, adopted }: { ctx: Ctx; adopted: string[] }) {
  const init = () => {
    Object.assign(WIFI, ctx.wifi ?? WIFI0) // the daily UI reads the Wi-Fi from a mock constant
    return freshInstall(ctx.sc, ctx.via, { online: ctx.online, scanned: ctx.found.length > 0, adopted, blackholed: ctx.found.filter((f) => ctx.units[f.id].blackhole).map((f) => f.id), names: Object.fromEntries(ctx.found.map((f) => [f.id, ctx.units[f.id].name])), known: ctx.known })
  }
  return (
    <StoreProvider init={init}>
      <SyncInternet online={ctx.online} />
      <VariantA />
    </StoreProvider>
  )
}

/** Keeps the daily UI's internet node in step with the WAN toggle. */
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
    const hw: Hw = p.get('hw') === 'complete' ? 'complete' : p.get('hw') === 'radio' ? 'radio' : 'plain'
    const wan = p.get('wan'), fw = p.get('fw')
    return {
      hw,
      via: hw === 'radio' && p.get('via') === 'wifi' ? 'wifi' : 'cable', // only a box with Wi-Fi has a setup Wi-Fi
      wan: wan === 'dead' || wan === 'none' ? wan : 'on',
      fw: fw === 'new' || fw === 'security' ? fw : 'current',
      run: 0,
    }
  }
  const [w, setW] = useState(read)
  const set = (patch: Partial<World>) => {
    const n = { ...w, ...patch }
    if (n.hw !== 'radio') n.via = 'cable'
    const u = new URL(location.href)
    u.search = ''
    u.searchParams.set('hw', n.hw); u.searchParams.set('via', n.via); u.searchParams.set('wan', n.wan); u.searchParams.set('fw', n.fw)
    history.replaceState(null, '', u)
    setW(n)
  }
  return [w, set] as const
}

/** In the page flow at the top, so it never covers our own controls. */
function Bar({ w, set }: { w: World; set: (p: Partial<World>) => void }) {
  const [min, setMin] = useState(false)
  const seg = <T extends string>(opts: [T, string][], cur: T, on: (v: T) => void) => (
    <div className="flex overflow-hidden rounded-lg bg-white/15">
      {opts.map(([v, l]) => <button key={v} onClick={() => on(v)} className={cx('px-2 py-1.5 font-semibold', cur === v && 'bg-white text-fuchsia-700')}>{l}</button>)}
    </div>
  )
  if (min) return <button onClick={() => setMin(false)} className="block w-full bg-fuchsia-700 py-0.5 text-[11px] font-bold text-white">PROTOTYPE · {SCENARIOS[w.hw].title} ▾</button>
  return (
    <div className="bg-fuchsia-700 p-2 text-white">
      <div className="mx-auto flex max-w-3xl flex-wrap items-center gap-1.5 text-[11px]">
        {seg([['plain', 'Plain box'], ['radio', 'Box with Wi-Fi'], ['complete', 'Managed gear']], w.hw, (hw) => set({ hw, run: w.run + 1 }))}
        {w.hw === 'radio' && seg([['cable', 'On a cable'], ['wifi', 'On setup Wi-Fi']], w.via, (via) => set({ via, run: w.run + 1 }))}
        {seg([['on', 'WAN works'], ['dead', 'No internet'], ['none', 'No cable']], w.wan, (wan) => set({ wan }))}
        {seg([['current', 'Firmware current'], ['new', 'Newer'], ['security', 'Security fix']], w.fw, (fw) => set({ fw, run: w.run + 1 }))}
        <button onClick={() => dispatchEvent(new Event('second-device'))} className="rounded-lg bg-white/15 px-2 py-1.5 font-semibold">Second device opens setup</button>
        <button onClick={() => set({ run: w.run + 1 })} className="rounded-lg bg-white/15 px-2 py-1.5 font-semibold">↺ Restart</button>
        <button onClick={() => setMin(true)} className="rounded-lg bg-white/15 px-2 py-1.5">▴</button>
      </div>
    </div>
  )
}
