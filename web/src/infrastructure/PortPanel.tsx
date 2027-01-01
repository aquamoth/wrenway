// A hub's front panel, in its sheet (#172, as the #161 prototype settled): every port for a cable, in
// the order the hub lists them, a known model in its own colours (pages/network/models.ts). Each port is
// a jack with lamps for its link, its traffic and its PoE (PortLamps.tsx, #341), outlined orange with
// an anomaly; the Internet's carries a globe in place of its number. More than eight ports are two rows, odd ports on
// top, as on the front of a switch. The item's own anomaly outlines the panel orange.
//
// Under the panel, one line says what is on the selected port: "Port 9 · Storage · 100 Mbit/s",
// "Port 3 · Free", "Port 2 · Internet", "Port 2 · Internet · Not connected" with its cable out, "Port 8 · Router, port 4 · 2.5 Gbit/s", and an anomaly's reason
// under it in orange. While its switch, or the router for its own ports (#344), tells the port's traffic (#340), its speed says how much of it
// the busier direction uses: "Port 9 · Storage · 37 / 1000 Mbit/s", or in MB/s where this device is
// set so (ui/trafficUnit.ts). The panel opens on a port (`firstPort`, or the one a followed cable arrives on),
// so the line is always there and nothing moves when another port is tapped. The name of what is at
// the other end follows the cable there (FollowLink.tsx). A port with PoE has a second line, its PoE,
// with a switch that turns it on or off where the router sets it (PoeLine.tsx, #237). Under them is the
// port's traffic, live (#386, traffic/LiveChart.tsx), there from the start, before any is read, so
// nothing moves when it is; not in the Black hole, where nothing is read.
import { useState, type ReactNode } from 'react'
import type { Infrastructure } from '../api/client'
import { useLive } from '../api/live'
import { faceOf } from '../pages/network/models'
import { ATTENTION } from '../pages/network/shapes'
import { INTERNET, LiveChart, PORT } from '../traffic/LiveChart'
import { cx } from '../ui/cx'
import { useTrafficUnit } from '../ui/trafficUnit'
import { plural } from '../ui/plural'
import type { Follow } from './follow'
import { FollowLink } from './FollowLink'
import { isNotSetUp } from './ItemAnomalies'
import { poeState } from './poe'
import { PoeLine } from './PoeLine'
import { PortLamps } from './PortLamps'
import { firstPort, portsOf, usageText, type PortView } from './ports'
import { useWatch } from './watch'

/** `beforeSetUp`: the router is to set it up, or does, so a port isn't outlined for not being set up yet (#364). */
export function PortPanel({ item, initial, follow, beforeSetUp = false }: { item: Infrastructure; initial?: number; follow?: Follow; beforeSetUp?: boolean }) {
  const infrastructure = useLive('infrastructure') ?? []
  const links = useLive('links') ?? []
  const devices = useLive('devices') ?? []
  const all = useLive('anomalies') ?? []
  const anomalies = beforeSetUp ? all.filter((a) => !isNotSetUp(a)) : all
  const ports = portsOf(item, { infrastructure, links, devices, anomalies })
  // Its ports' traffic as it is, while the panel is on the screen (#340).
  useWatch(item)
  // Until a port is tapped, the one it opens on, as the appliance has it now.
  const [chosen, setChosen] = useState(initial)
  const selected = ports.find((p) => p.port === chosen) ?? ports.find((p) => p.port === firstPort(ports))
  if (!selected) return null

  const face = faceOf({ kind: item.spec.kind, model: item.status.model ?? undefined })
  const flagged = anomalies.some(({ spec, status: { on } }) => !spec.accepted && on.item === item.id && on.port == null)
  const rows = ports.length > 8 ? 2 : 1
  const cols = Math.ceil(ports.length / rows)
  return (
    <section aria-label="Ports" className="mt-4 rounded-2xl bg-white p-4 shadow-sm">
      <div
        role="group"
        aria-label={`${item.spec.name}'s ports`}
        className="mx-auto grid w-fit max-w-full grid-flow-col gap-1 rounded-lg border-2 p-2"
        style={{ background: face.body, borderColor: flagged ? ATTENTION : face.stroke, gridTemplateRows: `repeat(${rows}, auto)`, gridTemplateColumns: `repeat(${cols}, minmax(0, 2.25rem))` }}
      >
        {ports.map((p) => {
          const poe = p.poe && poeState(item, p.port, p.poe)
          return (
            <button
              key={p.port}
              type="button"
              aria-label={`Port ${p.port}`}
              aria-pressed={p.port === selected.port}
              onClick={() => setChosen(p.port)}
              className={cx('relative flex aspect-square w-full items-center justify-center rounded-md text-xs font-semibold', p.port === selected.port && 'outline-2 outline-offset-2 outline-blue-600')}
              style={{ background: face.port, color: face.label, boxShadow: p.anomaly ? `inset 0 0 0 2px ${ATTENTION}` : undefined }}
            >
              {p.wan ? <Globe /> : <span className={p.far ? undefined : 'opacity-60'}>{p.port}</span>}
              <PortLamps linked={p.linked} bps={p.traffic && p.traffic.in_bps + p.traffic.out_bps} poe={poe || undefined} />
            </button>
          )
        })}
      </div>
      <PortLine port={selected} numbered={ports.length > 1} follow={follow} />
      {ports.some((p) => p.poe) && <PoeLine item={item} port={selected.port} poe={selected.poe} />}
      {!item.spec.black_hole && <PortChart item={item} port={selected} />}
    </section>
  )
}

/**
 * The selected port's traffic, live (#386): in and out, but download and upload for the Internet's. The
 * router's go back as far as it counted, a switch's or an access point's 10 minutes.
 */
function PortChart({ item, port }: { item: Infrastructure; port: PortView }) {
  return (
    <div className="mt-3">
      <LiveChart key={port.port} of={{ kind: 'port', item: item.id, port: port.port }} names={port.wan ? INTERNET : PORT} ranges={item.spec.kind === 'appliance' ? undefined : ['10 min']} range="10 min" height={170} />
    </div>
  )
}

/** What is on the selected port, in one line, and an anomaly's reason under it. */
function PortLine({ port, numbered, follow }: { port: PortView; numbered: boolean; follow?: Follow }) {
  const unit = useTrafficUnit()
  const far = port.far
  let what: ReactNode = 'Free'
  if (far?.kind === 'internet') what = 'Internet'
  else if (far?.kind === 'device') what = <FollowLink to={{ kind: 'device', id: far.id }} follow={follow}>{far.name}</FollowLink>
  else if (far?.kind === 'devices') what = plural(far.count, 'device')
  else if (far?.kind === 'item')
    what = (
      <>
        <FollowLink to={{ kind: 'item', id: far.id, port: far.port }} follow={follow}>
          {far.name}
        </FollowLink>
        {far.port !== undefined && `, port ${far.port}`}
      </>
    )
  const parts = [numbered && `Port ${port.port}`, what, port.unplugged ? 'Not connected' : usageText(port.speed, port.traffic, unit)].filter(Boolean)
  return (
    <div className="mt-3 text-sm">
      <p className={cx('font-medium', port.anomaly ? 'text-orange-700' : !far && 'text-slate-500')}>
        {parts.map((part, i) => (
          <span key={i}>
            {i > 0 && ' · '}
            {part}
          </span>
        ))}
      </p>
      {port.anomaly && <p className="mt-1 text-orange-700">{port.anomaly}</p>}
    </div>
  )
}

/** The Internet's port: a globe in place of its number. */
function Globe() {
  return (
    <svg viewBox="-6 -6 12 12" className="size-4" fill="none" stroke="currentColor" strokeWidth={1.1} role="img" aria-label="Internet">
      <circle r={4.6} />
      <ellipse rx={2} ry={4.6} />
      <path d="M-4.6,0 H4.6 M-3.9,-2.4 H3.9 M-3.9,2.4 H3.9" />
    </svg>
  )
}
