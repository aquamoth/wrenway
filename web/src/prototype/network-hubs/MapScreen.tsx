// PROTOTYPE (#161), throwaway: the Network tab as a star of hubs. The filters above the map (online
// state, one chip per access group) and the map filling the rest of the screen; a tap on a device, or
// on the selected hub, opens its sheet.
import { useMemo, useState } from 'react'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { filtered, GROUPS, NETWORK, type Attach, type Filter, type Item } from './data'
import { StarMap } from './StarMap'
import type { Variant } from './layout'

const SHOW: { show: Filter['show']; label: string }[] = [
  { show: 'all', label: 'All' },
  { show: 'online', label: 'Online' },
  { show: 'offline', label: 'Offline' },
]

export function MapScreen({ variant }: { variant: Variant }) {
  const [filter, setFilter] = useState<Filter>({ show: 'all', hidden: new Set() })
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set())
  const [sheet, setSheet] = useState<{ item: Item; parent?: Item; attach?: Attach } | null>(null)
  const [open, setOpen] = useState(false)
  const root = useMemo(() => filtered(NETWORK, filter), [filter])
  const fold = (id: string) =>
    setFolded((f) => {
      const next = new Set(f)
      if (!next.delete(id)) next.add(id)
      return next
    })
  const toggle = (id: string) => {
    const hidden = new Set(filter.hidden)
    if (!hidden.delete(id)) hidden.add(id)
    setFilter({ ...filter, hidden })
  }
  return (
    <div className="flex h-dvh flex-col bg-slate-100 text-slate-900">
      <div role="group" aria-label="Devices shown" className="flex shrink-0 gap-2 overflow-x-auto px-4 pt-3 pb-2 text-sm whitespace-nowrap">
        <div className="flex shrink-0 rounded-full bg-white p-0.5 shadow-sm">
          {SHOW.map(({ show, label }) => (
            <button key={show} type="button" aria-pressed={filter.show === show} onClick={() => setFilter({ ...filter, show })} className={cx('rounded-full px-3 py-1', filter.show === show ? 'bg-slate-800 text-white' : 'text-slate-600')}>
              {label}
            </button>
          ))}
        </div>
        {Object.values(GROUPS).map((g) => {
          const shown = !filter.hidden.has(g.id)
          return (
            <button
              key={g.id}
              type="button"
              aria-pressed={shown}
              onClick={() => toggle(g.id)}
              className={cx('shrink-0 rounded-full border px-2.5 py-1 font-medium', shown ? 'border-transparent' : 'border-slate-300 bg-transparent text-slate-400')}
              style={shown ? { background: g.bg, color: g.fg } : undefined}
            >
              <span aria-hidden="true">{g.icon} </span>
              {g.name}
            </button>
          )
        })}
      </div>
      <div className="min-h-0 flex-1">
        <StarMap
          root={root}
          folded={folded}
          onFold={fold}
          variant={variant}
          onOpen={(item, parent, attach) => {
            setSheet({ item, parent, attach })
            setOpen(true)
          }}
        />
      </div>
      {sheet && (
        <BottomSheet open={open} onClose={() => setOpen(false)} label={sheet.item.name}>
          <ItemSheet {...sheet} />
        </BottomSheet>
      )}
    </div>
  )
}

const speedText = (mbit: number) => (mbit >= 1000 ? `${mbit / 1000} Gbit/s` : `${mbit} Mbit/s`)

function ItemSheet({ item, parent, attach }: { item: Item; parent?: Item; attach?: Attach }) {
  const group = item.group ? GROUPS[item.group] : undefined
  const rows: [string, string][] = []
  if (item.modelName) rows.push(['Model', item.modelName])
  if (item.kind === 'router' && item.wan) rows.push(['Internet', `Port ${item.wan}`])
  if (parent && attach) {
    const where = attach.port !== undefined ? `${parent.name}, port ${attach.port}` : parent.kind === 'inferred' ? `Behind ${parent.name.toLowerCase()} on one port` : parent.name
    rows.push([attach.wifi ? 'Wi-Fi' : 'Connected to', where])
    if (attach.uplink !== undefined) rows.push(['Its uplink', `Port ${attach.uplink}`])
    if (attach.speed) rows.push(['Speed', speedText(attach.speed)])
    if (attach.signal !== undefined) rows.push(['Signal', `−${Math.abs(attach.signal)} dBm`])
  }
  if (item.kind === 'device') rows.push(['State', item.online === false ? 'Offline' : 'Online'])
  const anomaly = item.anomaly ?? attach?.anomaly
  return (
    <>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{item.icon ?? (item.kind === 'ap' ? '📶' : item.kind === 'router' ? '📦' : '🔀')}</span>
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-xl font-bold">{item.name}</h2>
          {group && (
            <span className="mt-1 inline-block rounded-full px-2.5 py-0.5 text-xs font-semibold" style={{ background: group.bg, color: group.fg }}>
              {group.icon} {group.name}
            </span>
          )}
        </div>
      </div>
      {item.kind === 'inferred' && <p className="mt-4 rounded-2xl bg-white p-4 text-slate-600 shadow-sm">Several devices answer behind this port, and nothing there says what it is: an unmanaged switch, or a computer running virtual machines.</p>}
      {anomaly && (
        <div className="mt-4 rounded-2xl border border-orange-300 bg-orange-50 p-4">
          <p>{anomaly.why}</p>
          {anomaly.fix && <p className="mt-2 text-slate-600">{anomaly.fix}</p>}
        </div>
      )}
      <div className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </>
  )
}
