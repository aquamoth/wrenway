// PROTOTYPE — Variant B: one time-ordered feed, no tabs. "Needs you", "Right now", "Coming up",
// then everyone at a glance. Everything else opens as a sheet from a row of big buttons.
import { useStore } from '../store'
import { HOUR, fmtIn, fmtWhen, groupState, upcoming, running, type Schedule } from '../mock'
import {
  Btn, Card, Dot, PauseButton, Section, SheetHost, aps, activeDevices, cx, devicesIn, familyGroups, groupById, problems,
  stateText, totalRate, useSheet,
} from '../ui'

export const name = 'Now and next feed'

export default function VariantB() {
  const { s, d } = useStore()
  const { sheet, open, close } = useSheet()
  const a = aps(s)
  const probs = problems(s)
  const fresh = devicesIn(s, 'untrusted')

  // Right now: every family group that isn't simply online
  const now = familyGroups(s).map((g) => ({ g, st: groupState(g, s.schedules, s.overrides, s.now) })).filter((x) => x.st.kind !== 'free')

  // Coming up: next blocks in the next 18 hours, across all schedules, earliest first
  const coming: { sc: Schedule; start: number; end: number; delayed: boolean }[] = []
  for (const sc of s.schedules) {
    const b = upcoming(sc, s.overrides, s.now)
    if (b && b.start - s.now < 18 * HOUR) coming.push({ sc, start: b.start, end: b.end, delayed: b.delayed })
    const r = running(sc, s.overrides, s.now)
    if (r) coming.push({ sc, start: r.end, end: -1, delayed: false }) // a "back online" event
  }
  coming.sort((x, y) => x.start - y.start)

  return (
    <div className="mx-auto min-h-dvh max-w-5xl pb-36">
      <button onClick={() => open({ k: 'network' })} className="pt-safe sticky top-0 z-20 flex w-full items-center gap-3 border-b border-slate-200 bg-white/95 px-4 py-3 text-left text-sm backdrop-blur">
        <Dot tone={probs.length ? 'amber' : 'green'} />
        <span className="font-semibold">Internet OK</span>
        <span className="text-slate-500">· {a.filter((n) => n.online).length}/{a.length} APs · {activeDevices(s).length} devices · ↓ {totalRate(s)} Mbps</span>
        <span className="ml-auto text-slate-400">›</span>
      </button>

      <div className="px-4 md:grid md:grid-cols-[1fr_20rem] md:gap-8">
        <div>
          {(fresh.length > 0 || probs.length > 0) && (
            <Section title="Needs you">
              <div className="space-y-2">
                {fresh.map((x) => (
                  <Card key={x.id} className="border-l-4 border-amber-400">
                    <div className="font-semibold">New device: {x.name}</div>
                    <div className="text-sm text-slate-500">Joined {fmtIn(x.firstSeen!, s.now)} · on slow, isolated internet until someone decides</div>
                    <div className="mt-3 flex gap-2"><Btn tone="primary" onClick={() => open({ k: 'device', id: x.id })}>Promote…</Btn><Btn onClick={() => open({ k: 'device', id: x.id })}>Look closer</Btn></div>
                  </Card>
                ))}
                {probs.map((p) => (
                  <Card key={p.id} className={cx('border-l-4', p.tone === 'red' ? 'border-red-500' : 'border-amber-400')}>
                    <div className="font-semibold">{p.text}</div>
                    <div className="text-sm text-slate-500">{p.detail}</div>
                    <div className="mt-3 flex gap-2">
                      <Btn onClick={() => d({ t: 'test', linkIds: [p.id.startsWith('l-') ? p.id : s.links.find((l) => l.to === p.id)!.id] })}>Test link</Btn>
                      <Btn tone="ghost" onClick={() => open({ k: 'node', id: p.id.startsWith('l-') ? s.links.find((l) => l.id === p.id)!.to : p.id })}>Details</Btn>
                    </div>
                  </Card>
                ))}
              </div>
            </Section>
          )}

          <Section title={`Right now · ${new Date(s.now).toTimeString().slice(0, 5)}`}>
            {now.length === 0 ? <Card className="text-slate-500">Every group is online.</Card> : (
              <div className="space-y-2">
                {now.map(({ g, st }) => (
                  <Card key={g.id}>
                    <button className="flex w-full items-center gap-3 text-left" onClick={() => open({ k: 'group', id: g.id })}>
                      <span className={cx('size-10 rounded-full', g.color)} />
                      <span className="flex-1">
                        <span className="block text-lg font-semibold">{g.name}</span>
                        <span className="block text-sm text-slate-600">{stateText(s, g).long}</span>
                      </span>
                    </button>
                    <div className="mt-3 flex flex-wrap gap-2">
                      {st.kind === 'paused' && <PauseButton g={g} />}
                      {st.kind === 'limited' && <>
                        <Btn tone="primary" onClick={() => d({ t: 'delay', scheduleId: st.schedule.id })}>+30 min online</Btn>
                        <Btn onClick={() => d({ t: 'end', scheduleId: st.schedule.id })}>End {st.schedule.name}</Btn>
                      </>}
                    </div>
                  </Card>
                ))}
              </div>
            )}
          </Section>

          <Section title="Coming up">
            <div className="relative ml-3 border-l-2 border-slate-200 pl-5">
              {coming.length === 0 && <div className="py-2 text-slate-500">Nothing scheduled in the next 18 hours.</div>}
              {coming.map((c, i) => (
                <div key={i} className="relative pb-5">
                  <span className={cx('absolute -left-[27px] top-1 size-3 rounded-full border-2 border-white', c.end < 0 ? 'bg-emerald-500' : 'bg-amber-500')} />
                  <div className="text-xs font-semibold tabular-nums text-slate-500">{fmtWhen(c.start, s.now)} · {fmtIn(c.start, s.now)}</div>
                  {c.end < 0 ? (
                    <div className="text-sm">{c.sc.groupIds.map((gid) => groupById(s, gid).name).join(' & ')} back online <span className="text-slate-500">({c.sc.name} ends)</span></div>
                  ) : (
                    <>
                      <div className="font-semibold">{c.sc.name}{c.delayed && <span className="ml-1 text-xs font-normal text-amber-700">delayed</span>}</div>
                      <div className="text-sm text-slate-600">{c.sc.groupIds.map((gid) => groupById(s, gid).name).join(' & ')} · {c.sc.limit.toLowerCase()} off until {fmtWhen(c.end, s.now)}</div>
                      <div className="mt-2 flex gap-2">
                        <button onClick={() => d({ t: 'delay', scheduleId: c.sc.id })} className="min-h-10 rounded-full bg-white px-4 text-sm font-semibold shadow-sm active:bg-slate-100">+30</button>
                        <button onClick={() => d({ t: 'skip', scheduleId: c.sc.id })} className="min-h-10 rounded-full bg-white px-4 text-sm font-semibold shadow-sm active:bg-slate-100">Skip</button>
                        <button onClick={() => open({ k: 'schedule', id: c.sc.id })} className="min-h-10 rounded-full px-3 text-sm text-slate-500">⋯</button>
                      </div>
                    </>
                  )}
                </div>
              ))}
            </div>
          </Section>
        </div>

        <div>
          <Section title="Everyone">
            <Card className="divide-y divide-slate-100 py-1">
              {familyGroups(s).map((g) => {
                const st = stateText(s, g)
                return (
                  <div key={g.id} className="flex items-center gap-3 py-2.5">
                    <button className="flex flex-1 items-center gap-3 text-left" onClick={() => open({ k: 'group', id: g.id })}>
                      <Dot tone={st.tone} />
                      <span className="flex-1"><span className="block font-medium">{g.name}</span><span className="block text-xs text-slate-500">{st.short} · {Math.round(g.timeOnline[6] * 10) / 10} h online today</span></span>
                    </button>
                    <PauseButton g={g} />
                  </div>
                )
              })}
            </Card>
          </Section>

          <div className="mt-6 grid grid-cols-3 gap-2">
            {[
              { icon: '🔑', label: 'Share Wi-Fi', k: 'share' as const },
              { icon: '🧳', label: 'Visitors', k: 'visitors' as const },
              { icon: '📱', label: 'Devices', k: 'devices' as const },
              { icon: '⚡', label: 'Speed test', k: 'network' as const },
              { icon: '📈', label: 'Monitoring', k: 'monitor' as const },
              { icon: '❔', label: 'New devices', k: 'untrusted' as const },
            ].map((t) => (
              <button key={t.label} onClick={() => open({ k: t.k })} className="flex flex-col items-center gap-1 rounded-2xl bg-white py-4 shadow-sm active:bg-slate-50">
                <span className="text-2xl">{t.icon}</span><span className="text-xs font-semibold">{t.label}</span>
              </button>
            ))}
          </div>
        </div>
      </div>
      <SheetHost sheet={sheet} open={open} close={close} />
    </div>
  )
}
