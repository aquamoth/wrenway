// A hub's front panel, in its sheet (#172, as the #161 prototype settled): every port for a cable, in
// the order the hub lists them, a known model in its own colours (pages/network/models.ts). A port's
// colour is its link's state, as on the map: dark free, green in use, orange with an anomaly; the
// Internet's carries a globe in place of its number. More than eight ports are two rows, odd ports on
// top, as on the front of a switch. The item's own anomaly outlines the panel orange.
//
// Under the panel, one line says what is on the selected port: "Port 9 · Storage · 100 Mbit/s",
// "Port 3 · Free", "Port 2 · Internet", "Port 8 · Router, port 4 · 2.5 Gbit/s", and an anomaly's reason
// under it in orange. The panel opens on a port (`firstPort`, or the one a followed cable arrives on),
// so the line is always there and nothing moves when another port is tapped. The name of what is at
// the other end follows the cable there (FollowLink.tsx). A port with PoE has a second line, its PoE,
// with a switch that turns it on or off where the router sets it (PoeLine.tsx, #237), and a dot in its
// upper right corner (#337): yellow while its PoE is on, dark orange while it is off, blinking in the
// colour it is turning to until the switch has followed. A port without PoE has no dot.
import { useState, type ReactNode } from 'react'
import type { Infrastructure } from '../api/client'
import { useLive } from '../api/live'
import { faceOf } from '../pages/network/models'
import { ATTENTION } from '../pages/network/shapes'
import { cx } from '../ui/cx'
import { plural } from '../ui/plural'
import type { Follow } from './follow'
import { FollowLink } from './FollowLink'
import { speedText } from './ItemLinks'
import { poeState } from './poe'
import { PoeLine } from './PoeLine'
import { firstPort, portsOf, type PortView } from './ports'

const GREEN = '#10b981'

export function PortPanel({ item, initial, follow }: { item: Infrastructure; initial?: number; follow?: Follow }) {
  const infrastructure = useLive('infrastructure') ?? []
  const links = useLive('links') ?? []
  const devices = useLive('devices') ?? []
  const anomalies = useLive('anomalies') ?? []
  const ports = portsOf(item, { infrastructure, links, devices, anomalies })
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
          const fill = p.anomaly ? ATTENTION : p.far ? GREEN : face.port
          const poe = p.poe && poeState(item, p.port, p.poe)
          return (
            <button
              key={p.port}
              type="button"
              aria-label={`Port ${p.port}`}
              aria-pressed={p.port === selected.port}
              onClick={() => setChosen(p.port)}
              className={cx('relative flex aspect-square w-full items-center justify-center rounded-md text-xs font-semibold', p.port === selected.port && 'outline-2 outline-offset-2 outline-blue-600')}
              style={{ background: fill, color: p.far ? '#ffffff' : face.label }}
            >
              {p.wan ? <Globe /> : <span className={p.far ? undefined : 'opacity-60'}>{p.port}</span>}
              {poe && (
                <span
                  aria-hidden="true"
                  data-poe={poe.on ? 'on' : 'off'}
                  data-changing={poe.changing || undefined}
                  className={cx('absolute top-0.5 right-0.5 size-2 rounded-full ring-1 ring-black/40', poe.on ? 'bg-yellow-300' : 'bg-orange-700', poe.changing && 'motion-safe:animate-blink')}
                />
              )}
            </button>
          )
        })}
      </div>
      <PortLine port={selected} numbered={ports.length > 1} follow={follow} />
      {selected.poe && <PoeLine item={item} port={selected.port} poe={selected.poe} />}
    </section>
  )
}

/** What is on the selected port, in one line, and an anomaly's reason under it. */
function PortLine({ port, numbered, follow }: { port: PortView; numbered: boolean; follow?: Follow }) {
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
  const parts = [numbered && `Port ${port.port}`, what, port.speed && speedText(port.speed)].filter(Boolean)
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
