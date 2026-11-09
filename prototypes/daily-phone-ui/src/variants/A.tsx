// PROTOTYPE — Variant A: four tabs shaped like the reference app (Home, Family, Network, Devices).
// Bottom tab bar on a phone, a left rail at desktop width.
import { useState } from 'react'
import { useStore } from '../store'
import { WIFI, fmtDays, linkVerdict } from '../mock'
import {
  Card, Dot, Icon, DevicesPanel, NetworkPanel, PauseButton, Section, SheetHost, aps, activeDevices, cx, devicesIn, familyGroups,
  problems, scheduleLine, stateText, totalRate, useSheet, groupById,
  QrGlyph,
} from '../ui'

export const name = 'Tabs like the reference app'
type Tab = 'home' | 'family' | 'network' | 'devices'
const TABS: { id: Tab; label: string; icon: string }[] = [
  { id: 'home', label: 'Home', icon: '🏠' },
  { id: 'family', label: 'Family', icon: '👪' },
  { id: 'network', label: 'Network', icon: '📶' },
  { id: 'devices', label: 'Devices', icon: '📱' },
]

export default function VariantA() {
  const [tab, setTab] = useState<Tab>('home')
  const { sheet, open, close } = useSheet()
  return (
    <div className="min-h-full @3xl:flex">
      <nav className="hidden w-56 shrink-0 border-r border-slate-200 bg-white p-4 @3xl:block">
        <div className="mb-6 text-lg font-bold">{WIFI.ssid}</div>
        {TABS.map((t) => (
          <button key={t.id} onClick={() => setTab(t.id)} className={cx('mb-1 flex w-full items-center gap-3 rounded-xl px-3 py-2.5 text-left font-medium', tab === t.id ? 'bg-blue-50 text-blue-700' : 'text-slate-700 hover:bg-slate-50')}>
            <span>{t.icon}</span>{t.label}
          </button>
        ))}
      </nav>
      <main className="pt-safe mx-auto w-full max-w-3xl px-4 pb-40 @3xl:pb-16">
        {tab === 'home' && <Home go={setTab} open={open} />}
        {tab === 'family' && <Family open={open} />}
        {tab === 'network' && <><h1 className="mt-6 mb-4 text-2xl font-bold">Network</h1><NetworkPanel open={open} /></>}
        {tab === 'devices' && <><h1 className="mt-6 mb-2 text-2xl font-bold">Devices</h1><DevicesPanel open={open} /></>}
      </main>
      <nav className="pb-safe fixed inset-x-0 bottom-0 z-30 grid grid-cols-4 border-t border-slate-200 bg-white/95 backdrop-blur @3xl:hidden">
        {TABS.map((t) => (
          <button key={t.id} onClick={() => setTab(t.id)} className={cx('flex flex-col items-center py-2 text-[11px] font-medium', tab === t.id ? 'text-blue-600' : 'text-slate-500')}>
            <span className="text-xl">{t.icon}</span>{t.label}
          </button>
        ))}
      </nav>
      <SheetHost sheet={sheet} open={open} close={close} />
    </div>
  )
}

function Home({ go, open }: { go: (t: Tab) => void; open: ReturnType<typeof useSheet>['open'] }) {
  const { s, d } = useStore()
  const infra = s.nodes.filter((n) => n.kind !== 'internet')
  // Terse on purpose: one problem is named, several are counted. "Unit", not "device", which means the household's devices.
  const down = infra.filter((n) => !n.online).length
  const slow = s.links.filter((l) => linkVerdict(l, s.nodes) === 'slow').length
  const wanDown = s.nodes.some((n) => n.kind === 'internet' && !n.online)
  const status = wanDown ? 'No internet' : down + slow === 0 ? 'All online' : down + slow > 1 ? `${down + slow} problems` : down ? '1 unit offline' : '1 slow link'
  const tone = down || wanDown ? 'text-red-700' : slow ? 'text-amber-800' : 'text-slate-500'
  const fresh = devicesIn(s, 'untrusted')
  return (
    <div>
      <div className="flex justify-end pt-3"><button onClick={() => open({ k: 'me' })} className="size-10 rounded-full bg-white text-lg shadow-sm">👤</button></div>
      <h1 className="text-center text-3xl font-bold">{WIFI.ssid}</h1>
      <Card className="mt-6" onClick={() => go('network')}>
        <div className="flex items-center gap-4">
          <div className="text-4xl">📡</div>
          <div className="flex-1">
            <div className="font-semibold">{infra.length} network unit{infra.length === 1 ? '' : 's'}</div>
            <div className={cx('text-sm', tone)}>{status}</div>
          </div>
          <span className="text-slate-400">›</span>
        </div>
      </Card>
      <Card className="mt-3" onClick={() => go('devices')}>
        <div className="flex items-center gap-4">
          <div className="text-4xl">📱</div>
          <div className="flex-1"><div className="font-semibold">{activeDevices(s).length} device{activeDevices(s).length === 1 ? '' : 's'}</div><div className="text-sm text-slate-500">{totalRate(s)} Mbps down right now</div></div>
          <span className="text-slate-400">›</span>
        </div>
      </Card>
      {fresh.length > 0 && (
        <Card className="mt-3 border border-amber-200 bg-amber-50" onClick={() => open({ k: 'untrusted' })}>
          <div className="flex items-center gap-4">
            <Icon value={groupById(s, 'untrusted').icon} className="text-4xl" size="size-10" />
            <div className="min-w-0 flex-1"><div className="font-semibold">{fresh.length} untrusted device{fresh.length === 1 ? '' : 's'}</div><div className="truncate text-sm text-slate-600">{fresh.map((x) => x.name).join(', ')}</div></div>
            <span className="text-slate-400">›</span>
          </div>
        </Card>
      )}
      <div className="mt-6 grid grid-cols-2 gap-3">
        {[
          { icon: <QrGlyph />, label: 'Share Wi-Fi', on: () => open({ k: 'share' }) },
          { icon: '👪', label: 'Family Wi-Fi', on: () => go('family') },
        ].map((t) => (
          <button key={t.label} onClick={t.on} className="flex aspect-[4/3] flex-col items-center justify-center gap-1 rounded-2xl bg-white shadow-sm active:bg-slate-50">
            <span className="text-3xl">{t.icon}</span><span className="text-sm font-semibold">{t.label}</span>
          </button>
        ))}
      </div>
    </div>
  )
}

function Family({ open }: { open: ReturnType<typeof useSheet>['open'] }) {
  const { s } = useStore()
  return (
    <div>
      <h1 className="mt-6 text-2xl font-bold">Family Wi-Fi</h1>
      <Section title="Groups" action={s.role === 'owner' && <button className="text-sm font-semibold text-blue-600" onClick={() => open({ k: 'newGroup' })}>+ New group</button>}>
        <div className="grid gap-3 @3xl:grid-cols-2">
          {familyGroups(s).map((g) => {
            const st = stateText(s, g)
            return (
              <Card key={g.id} onClick={() => open({ k: 'group', id: g.id })}>
                <div className="flex items-center gap-3">
                  <Icon value={g.icon} className="text-4xl" size="size-10" />
                  <div className="min-w-0 flex-1">
                    <div className="font-semibold">{g.name}</div>
                    <div className="text-xs text-slate-500">{devicesIn(s, g.id).length} device{devicesIn(s, g.id).length === 1 ? '' : 's'} · Filtering: {g.filtering}</div>
                  </div>
                  <PauseButton g={g} />
                </div>
                <div className="mt-2 flex items-center gap-2 text-sm"><Dot tone={st.tone} />{st.long}</div>
              </Card>
            )
          })}
        </div>
      </Section>
      <Section title="Schedules" action={<button className="text-sm font-semibold text-blue-600" onClick={() => open({ k: 'scheduleEdit' })}>+ New schedule</button>}>
        <Card className="divide-y divide-slate-100 py-1">
          {s.schedules.map((sc) => (
            <button key={sc.id} onClick={() => open({ k: 'schedule', id: sc.id })} className={cx('flex w-full items-center gap-3 py-3 text-left', !sc.active && 'opacity-40')}>
              <div className="flex-1">
                <div className="font-semibold">{sc.name}</div>
                <div className="text-xs text-slate-500">{sc.start}–{sc.end} · {fmtDays(sc.days)} · {sc.groupIds.map((g) => groupById(s, g).name).join(', ')}</div>
                <div className="text-xs text-slate-700">{scheduleLine(s, sc)}</div>
              </div>
              <span className="text-xl text-slate-400">⋯</span>
            </button>
          ))}
        </Card>
      </Section>
    </div>
  )
}
