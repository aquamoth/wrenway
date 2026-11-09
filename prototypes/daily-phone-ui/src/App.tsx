// PROTOTYPE — throwaway. Question: how should the household's daily jobs look and behave on a phone?
// Plan: three structurally different variants of the whole daily UI on one page, switchable via ?variant=A|B|C.
// Mock data only, no backend. The prototype bar also switches role (manager/owner), how name, icon and group are edited (✎1–3), and moves the clock.
// Round 2 (after the first reaction): variant A is the base; B and C are kept only for comparison.
import { useEffect, useState } from 'react'
import { StoreProvider, useStore } from './store'
import { HOUR, MIN, fmtTime, groupState } from './mock'
import { cx } from './ui'
import VariantA, { name as nameA } from './variants/A'
import VariantB, { name as nameB } from './variants/B'
import VariantC, { name as nameC } from './variants/C'

const VARIANTS = [
  { key: 'A', name: nameA, C: VariantA },
  { key: 'B', name: nameB, C: VariantB },
  { key: 'C', name: nameC, C: VariantC },
]

function useVariant() {
  const get = () => new URLSearchParams(location.search).get('variant')?.toUpperCase() ?? 'A'
  const [v, setV] = useState(get)
  useEffect(() => {
    const h = () => setV(get())
    window.addEventListener('popstate', h)
    return () => window.removeEventListener('popstate', h)
  }, [])
  const set = (k: string) => {
    const u = new URL(location.href)
    u.searchParams.set('variant', k)
    history.replaceState(null, '', u)
    setV(k)
    window.scrollTo(0, 0)
  }
  return [VARIANTS.find((x) => x.key === v) ? v : 'A', set] as const
}

export default function App() {
  return (
    <StoreProvider>
      <Shell />
    </StoreProvider>
  )
}

function Shell() {
  const [v, setV] = useVariant()
  const cur = VARIANTS.find((x) => x.key === v)!
  const C = cur.C
  return (
    <>
      <C key={v} />
      <Toast />
      {import.meta.env.DEV && <PrototypeBar current={v} set={setV} />}
    </>
  )
}

function Toast() {
  const { s } = useStore()
  const [shown, setShown] = useState<number | null>(null)
  useEffect(() => {
    if (!s.toast) return
    setShown(s.toast.id)
    const t = setTimeout(() => setShown(null), 2500)
    return () => clearTimeout(t)
  }, [s.toast])
  if (!s.toast || shown !== s.toast.id) return null
  return (
    <div className="pointer-events-none fixed inset-x-0 top-4 z-50 flex justify-center px-4" style={{ marginTop: 'env(safe-area-inset-top)' }}>
      <div className="rounded-full bg-slate-900 px-4 py-2 text-sm font-medium text-white shadow-lg">{s.toast.msg}</div>
    </div>
  )
}

function PrototypeBar({ current, set }: { current: string; set: (k: string) => void }) {
  const { s, d } = useStore()
  const [min, setMin] = useState(false)
  const [state, setState] = useState(false)
  const i = VARIANTS.findIndex((x) => x.key === current)
  const step = (n: number) => set(VARIANTS[(i + n + VARIANTS.length) % VARIANTS.length].key)

  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement
      if (t.closest('input, textarea, select, [contenteditable]')) return
      if (e.key === 'ArrowLeft') step(-1)
      if (e.key === 'ArrowRight') step(1)
    }
    window.addEventListener('keydown', h)
    return () => window.removeEventListener('keydown', h)
  })

  if (min) return (
    <button onClick={() => setMin(false)} className="fixed right-3 bottom-24 z-50 rounded-full bg-fuchsia-600 px-3 py-2 text-xs font-bold text-white shadow-xl md:bottom-4">
      {current} ▴
    </button>
  )

  return (
    <div className="fixed inset-x-0 bottom-20 z-50 flex justify-center px-2 md:bottom-4">
      <div className="w-full max-w-md rounded-2xl bg-fuchsia-700 p-2 text-white shadow-2xl ring-2 ring-fuchsia-300">
        {state && (
          <pre className="mb-2 max-h-48 overflow-auto rounded-lg bg-black/40 p-2 text-[10px] leading-snug">
            {s.groups.map((g) => { const st = groupState(g, s.schedules, s.overrides, s.now); return `${g.name}: ${st.kind}${st.kind === 'limited' ? ` by ${st.schedule.name}` : ''}` }).join('\n')}
            {'\n\noverrides:\n'}{s.overrides.map((o) => `  ${o.kind} ${o.blockKey.split('@')[0]}${o.kind === 'delay' ? ` → ${fmtTime(o.newStart)}` : ''}`).join('\n') || '  none'}
            {'\ntesting: '}{s.testing.join(', ') || 'idle'}
          </pre>
        )}
        <div className="flex items-center gap-1">
          <button onClick={() => step(-1)} className="size-9 rounded-lg bg-white/15 text-lg">‹</button>
          <div className="min-w-0 flex-1 truncate text-center text-xs font-semibold">{current} — {VARIANTS[i].name}</div>
          <button onClick={() => step(1)} className="size-9 rounded-lg bg-white/15 text-lg">›</button>
          <button onClick={() => setMin(true)} className="size-9 rounded-lg bg-white/15 text-xs">▾</button>
        </div>
        <div className="mt-1.5 flex items-center gap-1 text-[11px]">
          <div className="flex overflow-hidden rounded-lg bg-white/15">
            {(['manager', 'owner'] as const).map((r) => (
              <button key={r} onClick={() => d({ t: 'role', role: r })} className={cx('px-2 py-1.5 font-semibold capitalize', s.role === r && 'bg-white text-fuchsia-700')}>{r}</button>
            ))}
          </div>
          <div className="flex overflow-hidden rounded-lg bg-white/15" title="How name, icon and group are edited">
            {([1, 2, 3] as const).map((n) => (
              <button key={n} onClick={() => d({ t: 'headVariant', v: n })} className={cx('px-2 py-1.5 font-semibold', s.headVariant === n && 'bg-white text-fuchsia-700')}>✎{n}</button>
            ))}
          </div>
          <span className="ml-auto font-mono tabular-nums">{fmtTime(s.now)}</span>
          <button onClick={() => d({ t: 'tick', ms: 30 * MIN })} className="rounded-lg bg-white/15 px-2 py-1.5 font-semibold">+30m</button>
          <button onClick={() => d({ t: 'tick', ms: 2 * HOUR })} className="rounded-lg bg-white/15 px-2 py-1.5 font-semibold">+2h</button>
          <button onClick={() => d({ t: 'reset' })} className="rounded-lg bg-white/15 px-2 py-1.5 font-semibold">↺</button>
          <button onClick={() => setState(!state)} className={cx('rounded-lg px-2 py-1.5 font-semibold', state ? 'bg-white text-fuchsia-700' : 'bg-white/15')}>state</button>
        </div>
      </div>
    </div>
  )
}
