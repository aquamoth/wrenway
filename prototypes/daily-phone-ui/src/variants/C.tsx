// PROTOTYPE — Variant C: a live network map on top (tap a link to test it, tap a box for details),
// big group tiles below with the pause button on each. Schedules live inside a group, not on their own list.
import { useState } from 'react'
import { useStore } from '../store'
import { ICON, WIFI, linkVerdict } from '../mock'
import { Dot, PauseButton, SheetHost, cx, devicesIn, familyGroups, linkFor, stateText, useSheet, verdictTone, type SheetRef } from '../ui'

export const name = 'Network map and group tiles'

export default function VariantC() {
  const { s, d } = useStore()
  const { sheet, open, close } = useSheet()
  const [menu, setMenu] = useState(false)
  const fresh = devicesIn(s, 'untrusted')
  return (
    <div className="mx-auto min-h-dvh max-w-6xl pb-36">
      <header className="pt-safe flex items-center gap-2 px-4 pt-4">
        <h1 className="flex-1 text-xl font-bold">{WIFI.ssid}</h1>
        {fresh.length > 0 && <button onClick={() => open({ k: 'untrusted' })} className="min-h-10 rounded-full bg-amber-100 px-3 text-sm font-semibold text-amber-800">❔ {fresh.length} new</button>}
        <button onClick={() => open({ k: 'share' })} className="size-10 rounded-full bg-white shadow-sm">🔑</button>
        <div className="relative">
          <button onClick={() => setMenu(!menu)} className="size-10 rounded-full bg-white shadow-sm">☰</button>
          {menu && (
            <div className="absolute right-0 z-30 mt-2 w-48 overflow-hidden rounded-2xl bg-white shadow-lg" onClick={() => setMenu(false)}>
              {([['📱 Devices', { k: 'devices' }], ['🧳 Visitors', { k: 'visitors' }], ['📈 Monitoring', { k: 'monitor' }], ['📶 Network list', { k: 'network' }]] as [string, SheetRef][]).map(([l, r]) => (
                <button key={l} onClick={() => open(r)} className="block w-full px-4 py-3 text-left text-sm active:bg-slate-100">{l}</button>
              ))}
            </div>
          )}
        </div>
      </header>

      <div className="md:grid md:grid-cols-2 md:gap-6 md:px-4">
        <section className="mx-3 mt-4 rounded-3xl bg-white p-3 shadow-sm">
          <div className="mb-1 flex items-center justify-between px-1">
            <span className="text-xs font-bold uppercase tracking-wide text-slate-500">Network</span>
            <button onClick={() => d({ t: 'test', linkIds: s.links.map((l) => l.id) })} className="min-h-9 rounded-full bg-blue-50 px-3 text-xs font-semibold text-blue-700">⚡ Test every link</button>
          </div>
          <div className="overflow-x-auto pb-1"><div className="mx-auto w-fit"><TreeNode id="internet" open={open} /></div></div>
          <div className="mt-2 flex justify-center gap-4 text-[11px] text-slate-500"><span>Tap a box for details</span><span>Tap a line to test it</span></div>
        </section>

        <section className="mt-4 px-3">
          <div className="mb-2 px-1 text-xs font-bold uppercase tracking-wide text-slate-500">Groups</div>
          <div className="grid grid-cols-2 gap-3">
            {familyGroups(s).map((g) => {
              const st = stateText(s, g)
              return (
                <div role="button" key={g.id} onClick={() => open({ k: 'group', id: g.id })}
                  className={cx('flex min-h-40 cursor-pointer flex-col rounded-3xl p-3 text-left shadow-sm active:scale-[0.98]', g.paused ? 'bg-red-50 ring-2 ring-red-400' : st.tone === 'amber' ? 'bg-amber-50' : 'bg-white')}>
                  <span className={cx('h-1.5 w-10 rounded-full', g.color)} />
                  <span className="mt-2 text-lg font-bold leading-tight">{g.name}</span>
                  <span className="text-xs text-slate-500">{devicesIn(s, g.id).length} device{devicesIn(s, g.id).length === 1 ? '' : 's'}</span>
                  <span className={cx('mt-1 flex-1 text-sm font-semibold', g.paused ? 'text-red-700' : st.tone === 'amber' ? 'text-amber-800' : 'text-emerald-700')}>{g.paused ? 'Paused' : st.tone === 'amber' ? st.long.split(':')[0] + ' until ' + st.long.split('until ')[1] : 'Online'}</span>
                  <span className="mt-2"><PauseButton g={g} /></span>
                </div>
              )
            })}
          </div>
        </section>
      </div>
      <SheetHost sheet={sheet} open={open} close={close} />
    </div>
  )
}

function TreeNode({ id, open }: { id: string; open: (r: SheetRef) => void }) {
  const { s } = useStore()
  const n = s.nodes.find((x) => x.id === id)!
  const kids = s.nodes.filter((x) => x.parent === id)
  const devs = s.devices.filter((x) => x.nodeId === id).length
  return (
    <div className="flex flex-col items-center">
      <button onClick={() => n.kind !== 'internet' && open({ k: 'node', id })}
        className={cx('flex w-[5.5rem] flex-col items-center rounded-2xl border px-1 py-1.5', n.online ? 'border-slate-200 bg-slate-50' : 'border-red-300 bg-red-50')}>
        <span className="text-xl leading-none">{ICON[n.kind]}</span>
        <span className="mt-0.5 line-clamp-2 text-center text-[11px] font-semibold leading-tight">{n.name}</span>
        <span className="mt-0.5 flex items-center gap-1 text-[10px] text-slate-500"><Dot tone={n.online ? 'green' : 'red'} />{n.online ? (devs ? `${devs} dev` : 'OK') : 'Offline'}</span>
      </button>
      {kids.length > 0 && (
        <>
          <div className="h-2 w-0.5 bg-slate-300" />
          <div className="flex">
            {kids.map((c, i) => (
              <div key={c.id} className="relative flex flex-col items-center px-0.5">
                {kids.length > 1 && <div className={cx('absolute top-0 h-0.5 bg-slate-300', i === 0 ? 'left-1/2 right-0' : i === kids.length - 1 ? 'left-0 right-1/2' : 'inset-x-0')} />}
                <Edge nodeId={c.id} />
                <TreeNode id={c.id} open={open} />
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  )
}

function Edge({ nodeId }: { nodeId: string }) {
  const { s, d } = useStore()
  const l = linkFor(s, nodeId)!
  const v = linkVerdict(l, s.nodes)
  const busy = s.testing.includes(l.id)
  const line = { green: 'bg-emerald-400', amber: 'bg-amber-400', red: 'bg-red-400', grey: 'bg-slate-300' }[verdictTone(v)]
  return (
    <button onClick={() => d({ t: 'test', linkIds: [l.id] })} className="flex h-12 flex-col items-center">
      <span className={cx('w-1 flex-1 rounded', line, busy && 'animate-pulse')} />
      <span className={cx('rounded-full px-1.5 text-[10px] font-semibold tabular-nums', v === 'slow' ? 'bg-amber-100 text-amber-800' : v === 'down' ? 'bg-red-100 text-red-700' : 'text-slate-500')}>
        {busy ? '…' : v === 'down' ? '✕' : l.last ? `${l.last.down}${v === 'slow' ? ' ⚠' : ''}` : '?'}
      </span>
      <span className={cx('w-1 flex-1 rounded', line, busy && 'animate-pulse')} />
    </button>
  )
}
