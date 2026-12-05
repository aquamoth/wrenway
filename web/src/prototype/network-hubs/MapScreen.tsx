// PROTOTYPE (#161), throwaway: the Network tab as a star of hubs, the map filling the screen. Online
// devices only at first; the funnel in the corner opens the filters (online or all, and each access
// group), and a dot on it says a filter other than that is on. A tap on a device, or on the selected
// hub, opens its sheet. In a hub's sheet, the name of what is on the other end of a port follows the
// cable: the map's focus moves there and the sheet shows it, a hub with that cable's port selected.
import { useMemo, useState, type ReactNode } from 'react'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { filtered, GROUPS, index, NETWORK, type Attach, type Filter, type Item } from './data'
import { HubIcon, PortPanel } from './art'
import { StarMap } from './StarMap'

/** Everything, whatever the filters hide: a port whose device is filtered off the map is still in use. */
const { all: ALL, parent: PARENT } = index(NETWORK)

const DEFAULT: Filter = { show: 'online', hidden: new Set() }

/** Where to go: an item, and for a hub, the port to select on its panel. */
type Follow = (id: string, port?: number) => void

export function MapScreen() {
  const [filter, setFilter] = useState<Filter>(DEFAULT)
  const [filtering, setFiltering] = useState(false)
  const [sheet, setSheet] = useState<{ id: string; port?: number } | null>(null)
  const [open, setOpen] = useState(false)
  const [focus, setFocus] = useState<{ id: string }>()
  const root = useMemo(() => filtered(NETWORK, filter), [filter])
  const changed = filter.show !== DEFAULT.show || filter.hidden.size > 0
  const follow: Follow = (id, port) => {
    setSheet({ id, port })
    setFocus({ id })
  }
  const item = sheet ? ALL.get(sheet.id) : undefined
  return (
    <div className="relative h-dvh bg-slate-100 text-slate-900">
      <StarMap
        root={root}
        focus={focus}
        onOpen={(i) => {
          setSheet({ id: i.id })
          setOpen(true)
        }}
      />
      <button
        type="button"
        aria-label={changed ? 'Filters, some on' : 'Filters'}
        onClick={() => setFiltering(true)}
        className="absolute top-3 right-3 flex size-11 items-center justify-center rounded-full bg-white text-slate-700 shadow-md active:bg-slate-50"
      >
        <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth={2} strokeLinejoin="round" aria-hidden="true">
          <path d="M3.5 5h17l-6.5 7.5V19l-4 1.5v-8z" />
        </svg>
        {changed && <span className="absolute top-2 right-2 size-2.5 rounded-full bg-blue-600 ring-2 ring-white" />}
      </button>
      <BottomSheet open={filtering} onClose={() => setFiltering(false)} label="Filters">
        <Filters filter={filter} onChange={setFilter} />
      </BottomSheet>
      {item && (
        <BottomSheet open={open} onClose={() => setOpen(false)} label={item.name}>
          <ItemSheet key={`${item.id}-${sheet?.port}`} item={item} port={sheet?.port} follow={follow} />
        </BottomSheet>
      )}
    </div>
  )
}

/** Online devices or all of them, and which access groups. */
function Filters({ filter, onChange }: { filter: Filter; onChange: (f: Filter) => void }) {
  const toggle = (id: string) => {
    const hidden = new Set(filter.hidden)
    if (!hidden.delete(id)) hidden.add(id)
    onChange({ ...filter, hidden })
  }
  return (
    <>
      <div role="group" aria-label="Devices shown" className="flex rounded-xl bg-slate-200 p-1">
        {(['online', 'all'] as const).map((show) => (
          <button key={show} type="button" aria-pressed={filter.show === show} onClick={() => onChange({ ...filter, show })} className={cx('min-h-10 flex-1 rounded-lg font-semibold', filter.show === show ? 'bg-white shadow-sm' : 'text-slate-600')}>
            {show === 'online' ? 'Online' : 'All'}
          </button>
        ))}
      </div>
      <div className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-4 shadow-sm">
        {Object.values(GROUPS).map((g) => {
          const shown = !filter.hidden.has(g.id)
          return (
            <label key={g.id} className="flex min-h-12 items-center gap-3">
              <span aria-hidden="true">{g.icon}</span>
              <span className="flex-1">{g.name}</span>
              <input type="checkbox" role="switch" checked={shown} onChange={() => toggle(g.id)} className="peer sr-only" />
              <span aria-hidden="true" className="relative h-7 w-12 rounded-full bg-slate-300 transition-colors peer-checked:bg-blue-600 after:absolute after:top-0.5 after:left-0.5 after:size-6 after:rounded-full after:bg-white after:shadow after:transition-transform peer-checked:after:translate-x-5" />
            </label>
          )
        })}
      </div>
    </>
  )
}

const speedText = (mbit: number) => (mbit >= 1000 ? `${mbit / 1000} Gbit/s` : `${mbit} Mbit/s`)

/** A name that follows the cable to what it names. */
function Go({ to, port, follow, children }: { to: string; port?: number; follow: Follow; children: ReactNode }) {
  return (
    <button type="button" onClick={() => follow(to, port)} className="font-semibold text-blue-600 underline decoration-blue-300 underline-offset-2">
      {children}
    </button>
  )
}

function ItemSheet({ item, port, follow }: { item: Item; port?: number; follow: Follow }) {
  const up = PARENT.get(item.id)
  const parent = up?.item
  const attach = up?.attach
  const group = item.group ? GROUPS[item.group] : undefined
  // A router, switch or access point shows its front panel, which says what its links are.
  const panel = item.kind === 'router' || item.kind === 'switch' || item.kind === 'ap'
  const rows: [string, ReactNode][] = []
  if (item.modelName) rows.push(['Model', item.modelName])
  if (parent && attach && !panel) {
    const where =
      attach.port !== undefined ? (
        <>
          <Go to={parent.id} port={attach.port} follow={follow}>{parent.name}</Go>, port {attach.port}
        </>
      ) : parent.kind === 'inferred' ? (
        `Behind ${parent.name.toLowerCase()} on one port`
      ) : (
        <Go to={parent.id} follow={follow}>{parent.name}</Go>
      )
    rows.push([attach.wifi ? 'Wi-Fi' : 'Connected to', where])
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
            <p className="text-sm text-slate-500">
              {group.icon} {group.name}
            </p>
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
      {panel && <Ports item={item} parent={parent} attach={attach} initial={port} follow={follow} />}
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
 * (the router's internet), or the port a followed cable arrives on, so that line is always there and
 * nothing moves when another port is tapped. What is on the other end is named as a link that follows
 * the cable there.
 */
function Ports({ item, parent, attach, initial, follow }: { item: Item; parent?: Item; attach?: Attach; initial?: number; follow: Follow }) {
  const uplink = attach?.uplink
  const [port, setPort] = useState(() => initial ?? uplink ?? item.wan ?? item.children.find((a) => a.port !== undefined)?.port ?? 1)
  const on = item.children.find((a) => a.port === port)
  let what: ReactNode = 'Free'
  let speed: number | undefined
  let anomaly: Attach['anomaly']
  if (port === item.wan) what = 'Internet'
  else if (port === uplink && parent && attach) {
    what =
      attach.port !== undefined ? (
        <>
          <Go to={parent.id} port={attach.port} follow={follow}>{parent.name}</Go>, port {attach.port}
        </>
      ) : (
        <Go to={parent.id} follow={follow}>{parent.name}</Go>
      )
    speed = attach.speed
  } else if (on) {
    what = (
      <Go to={on.item.id} port={on.uplink} follow={follow}>
        {on.item.name}
      </Go>
    )
    speed = on.speed
    anomaly = on.anomaly
  }
  const parts: ReactNode[] = [(item.ports ?? 1) > 1 && `Port ${port}`, what, speed && speedText(speed)].filter(Boolean)
  return (
    <div className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
      <PortPanel item={item} uplink={uplink} selected={port} onSelect={setPort} />
      <p className={cx('mt-3 text-sm font-medium', anomaly ? 'text-orange-700' : what === 'Free' ? 'text-slate-500' : undefined)}>
        {parts.map((p, i) => (
          <span key={i}>
            {i > 0 && ' · '}
            {p}
          </span>
        ))}
      </p>
      {anomaly && <p className="mt-1 text-sm text-orange-700">{anomaly.why}</p>}
    </div>
  )
}
