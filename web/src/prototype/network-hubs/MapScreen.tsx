// PROTOTYPE (#161), throwaway: the Network tab as a star of hubs. The filters above the map (online
// state, one chip per access group) and the map filling the rest of the screen; a tap on a device, or
// on the selected hub, opens its sheet.
import { useMemo, useState } from 'react'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { filtered, GROUPS, index, NETWORK, type Attach, type Filter, type Item } from './data'
import { HubArt, PortPanel } from './art'
import { shapeOf } from './layout'
import { StarMap } from './StarMap'

const SHOW: { show: Filter['show']; label: string }[] = [
  { show: 'all', label: 'All' },
  { show: 'online', label: 'Online' },
  { show: 'offline', label: 'Offline' },
]

export function MapScreen() {
  const [filter, setFilter] = useState<Filter>({ show: 'all', hidden: new Set() })
  const [sheet, setSheet] = useState<{ item: Item; parent?: Item; attach?: Attach } | null>(null)
  const [open, setOpen] = useState(false)
  const root = useMemo(() => filtered(NETWORK, filter), [filter])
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
          onOpen={(item, parent, attach) => {
            setSheet({ item, parent, attach })
            setOpen(true)
          }}
        />
      </div>
      {sheet && (
        <BottomSheet open={open} onClose={() => setOpen(false)} label={sheet.item.name}>
          <ItemSheet key={sheet.item.id} {...sheet} />
        </BottomSheet>
      )}
    </div>
  )
}

const speedText = (mbit: number) => (mbit >= 1000 ? `${mbit / 1000} Gbit/s` : `${mbit} Mbit/s`)

/** Everything, whatever the filters hide: a port whose device is filtered off the map is still in use. */
const ALL = index(NETWORK).all

function ItemSheet({ item, parent, attach }: { item: Item; parent?: Item; attach?: Attach }) {
  const group = item.group ? GROUPS[item.group] : undefined
  // A router, switch or access point shows its front panel, which says what its links are.
  const panel = item.kind === 'router' || item.kind === 'switch' || item.kind === 'ap'
  const rows: [string, string][] = []
  if (item.modelName) rows.push(['Model', item.modelName])
  if (parent && attach && !panel) {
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
        {panel ? <HubIcon item={item} /> : <span className="text-4xl" aria-hidden="true">{item.icon ?? '🔀'}</span>}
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
      {panel && <Ports item={ALL.get(item.id) ?? item} parent={parent} attach={attach} />}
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

/**
 * A hub's front panel, every port on it, and under it what is on the port tapped: at first its uplink
 * (the router's internet), so that line is always there and nothing moves when another port is tapped.
 */
function Ports({ item, parent, attach }: { item: Item; parent?: Item; attach?: Attach }) {
  const uplink = attach?.uplink
  const [port, setPort] = useState(() => uplink ?? item.wan ?? item.children.find((a) => a.port !== undefined)?.port ?? 1)
  const on = item.children.find((a) => a.port === port)
  let what = 'Free'
  let speed: number | undefined
  let anomaly: Attach['anomaly']
  if (port === item.wan) what = 'Internet'
  else if (port === uplink && parent && attach) {
    what = attach.port !== undefined ? `${parent.name}, port ${attach.port}` : parent.name
    speed = attach.speed
  } else if (on) {
    what = on.item.name
    speed = on.speed
    anomaly = on.anomaly
  }
  return (
    <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
      <PortPanel item={item} uplink={uplink} selected={port} onSelect={setPort} />
      <p className={cx('mt-3 text-sm font-medium', anomaly ? 'text-orange-700' : what === 'Free' ? 'text-slate-500' : undefined)}>{[(item.ports ?? 1) > 1 && `Port ${port}`, what, speed && speedText(speed)].filter(Boolean).join(' · ')}</p>
      {anomaly && <p className="mt-1 text-sm text-orange-700">{anomaly.why}</p>}
    </div>
  )
}

/** A hub's sheet shows it as the map draws it, its disc and what it is, without its interfaces. */
function HubIcon({ item }: { item: Item }) {
  const r = shapeOf(item).round ?? 20
  return (
    <svg width={48} height={48} viewBox={`${-r - 2} ${-r - 2} ${2 * r + 4} ${2 * r + 4}`} aria-hidden="true" className="shrink-0">
      <HubArt item={item} selected={false} />
    </svg>
  )
}
