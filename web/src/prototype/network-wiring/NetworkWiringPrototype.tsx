// PROTOTYPE (#140), throwaway: the Network tab as a wiring scheme, three ways, on mock data
// (data.ts). Open with `pnpm prototype:network`, or `/?prototype=network-wiring&variant=A` on the dev
// server. Three variants, switchable from the floating bar or the arrow keys:
//
// A: the whole scheme, left to right, panned by scrolling and zoomed with + and −; any item with
//    children folds them away.
// B: one item at a time, drawn large, with only its nearest neighbours; tap one to move to it.
// C: the infrastructure top-down, fitted to the screen's width, every device a dot in its access
//    group's colour under the port it is on.
//
// Every item opens the same sheet (Details.tsx): links to confirm or change, an anomaly to accept.
import { useState } from 'react'
import { PrototypeSwitcher } from '../PrototypeSwitcher'
import type { Filter, Item } from './data'
import { GROUPS, ROUTER, filtered } from './data'
import { Details, type Marks } from './Details'
import { VariantA } from './VariantA'
import { VariantB } from './VariantB'
import { VariantC } from './VariantC'

const VARIANTS = [
  { key: 'A', name: 'Whole scheme' },
  { key: 'B', name: 'Neighbours' },
  { key: 'C', name: 'Infrastructure, devices as dots' },
]

export type VariantProps = { root: Item; marks: Marks; select: (item: Item) => void; selected: Item | null; focus: string; setFocus: (id: string) => void }

export function NetworkWiringPrototype() {
  const [variant, setVariant] = useState(() => new URLSearchParams(location.search).get('variant') ?? 'A')
  const [selected, setSelected] = useState<Item | null>(null)
  const [focus, setFocus] = useState('router')
  const [accepted, setAccepted] = useState(new Set<string>())
  const [confirmed, setConfirmed] = useState(new Set<string>())
  const [filter, setFilter] = useState<Filter>({ show: 'all', hidden: new Set() })
  const marks: Marks = {
    accepted,
    confirmed,
    accept: (k) => setAccepted(new Set(accepted).add(k)),
    confirm: (k) => setConfirmed(new Set(confirmed).add(k)),
  }
  const change = (key: string) => {
    const params = new URLSearchParams(location.search)
    params.set('variant', key)
    history.replaceState(null, '', `?${params}`)
    setVariant(key)
  }
  const root = filtered(ROUTER, filter)
  const props: VariantProps = { root, marks, select: setSelected, selected, focus, setFocus }
  return (
    <div className="flex h-dvh flex-col bg-slate-100 text-slate-900">
      <main className="pt-safe mx-auto flex min-h-0 w-full max-w-3xl flex-1 flex-col">
        <h1 className="mt-6 mb-3 px-4 text-2xl font-bold">Network</h1>
        <FilterBar filter={filter} onChange={setFilter} />
        <div className="relative min-h-0 flex-1">
          {variant === 'A' && <VariantA {...props} />}
          {variant === 'B' && <VariantB {...props} />}
          {variant === 'C' && <VariantC {...props} />}
        </div>
      </main>
      <nav className="pb-safe grid grid-cols-5 border-t border-slate-200 bg-white/95 text-[11px] font-medium text-slate-500">
        {[['🏠', 'Home'], ['👪', 'Family'], ['📶', 'Network'], ['📱', 'Devices'], ['⚙️', 'Settings']].map(([icon, label]) => (
          <span key={label} className={`flex flex-col items-center py-2 ${label === 'Network' ? 'text-blue-600' : ''}`}>
            <span className="text-xl">{icon}</span>
            {label}
          </span>
        ))}
      </nav>
      <Details
        item={selected}
        onClose={() => setSelected(null)}
        marks={marks}
        onFocus={
          variant === 'B'
            ? undefined
            : (item) => {
                setFocus(item.id)
                change('B')
              }
        }
      />
      <PrototypeSwitcher variants={VARIANTS} current={variant} onChange={change} />
    </div>
  )
}

/** Which known devices are drawn: all, online or offline, and which access groups' devices are hidden. */
function FilterBar({ filter, onChange }: { filter: Filter; onChange: (f: Filter) => void }) {
  return (
    <div className="flex gap-2 overflow-x-auto px-4 pb-3 text-sm whitespace-nowrap">
      <div className="flex shrink-0 rounded-full bg-white p-0.5 shadow-sm">
        {(['all', 'online', 'offline'] as const).map((s) => (
          <button key={s} type="button" onClick={() => onChange({ ...filter, show: s })} className={`rounded-full px-3 py-1 capitalize ${filter.show === s ? 'bg-slate-800 text-white' : 'text-slate-600'}`}>
            {s}
          </button>
        ))}
      </div>
      {Object.values(GROUPS).map((g) => {
        const hidden = filter.hidden.has(g.id)
        const toggle = () => {
          const next = new Set(filter.hidden)
          if (hidden) next.delete(g.id)
          else next.add(g.id)
          onChange({ ...filter, hidden: next })
        }
        return (
          <button key={g.id} type="button" onClick={toggle} aria-pressed={!hidden} className="shrink-0 rounded-full border-2 px-2.5 py-0.5" style={hidden ? { borderColor: '#cbd5e1', color: '#94a3b8' } : { borderColor: g.color, background: g.color, color: 'white' }}>
            {g.icon} {g.name}
          </button>
        )
      })}
    </div>
  )
}
