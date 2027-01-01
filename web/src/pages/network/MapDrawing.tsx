// The network map's drawing: every line, item and badge of a scene (scene.ts), each item a control of
// its own (a button in the list "Network"). It serves the map (NetworkMap.tsx) and its arranging
// (ArrangeMap.tsx), which says what a tap does, and can take hold of an item.
import type { KeyboardEvent, ReactNode } from 'react'
import { DeviceArt, GREYED, HubArt, HubLabel, InternetArt, SELECTED, SignalBadge, SpeedBadge, TrustedTick, type Reach } from './art'
import type { Drawn, Placed } from './layout'
import { elsewhereKey, FADED, labelDrop, type BadgeDrawn, type Mark, type Scene } from './scene'
import { ICON } from './shapes'
import type { Node } from './tree'

export type MapDrawingProps = {
  scene: Scene
  size: { w: number; h: number }
  /** The quiet mark under an item's name. */
  mark: (node: Node) => Mark | undefined
  /** Whether each hub, and the Internet, is reachable. */
  reach: (node: Node) => Reach
  internet: Reach
  /** A green tick on each switch or access point the owner trusted. */
  ticks?: boolean
  onHub: (placed: Placed) => void
  /** A tap on a device, a phone on the router's USB, or the Internet. */
  onDevice: (placed: Placed) => void
  /** While the owner arranges the map: a pointer went down on an item. */
  onGrab?: (node: Node) => void
  /** The item picked while arranging, by key: ringed. A hub's ring is its selected one. */
  picked?: string
  /** What is drawn under it all. */
  under?: ReactNode
}

const at = (d: Drawn) => `translate(${d.x},${d.y}) scale(${d.scale})`

export function MapDrawing({ scene: s, size, mark, reach, internet, ticks, onHub, onDevice, onGrab, picked, under }: MapDrawingProps) {
  const name = (node: Node) => [node.name, node.kind === 'device' || node.kind === 'phone' || node.apart ? mark(node)?.text : node.via].filter(Boolean).join(' ')
  const grab = (node: Node) => onGrab && (() => onGrab(node))
  const ring = (node: Node) => picked === node.key && <circle r={ICON + 4} fill="none" stroke={SELECTED} strokeWidth={2.5} />
  const internetArt = s.internet && <InternetArt node={s.internet.placed.node} labels={s.internet.labels} reach={internet} />
  /** What is on the level looked at, or what is `faded`, which lies under it, and isn't to be taken hold of. */
  const items = (faded: boolean) => {
    const level = faded ? { opacity: FADED, pointerEvents: onGrab && ('none' as const) } : {}
    return (
      <>
        {s.internet?.faded === faded && (
          <g key="internet" role="listitem" {...level}>
            <Control off={faded && !!onGrab} label={name(s.internet.placed.node)} current={picked === s.internet.placed.node.key} onActivate={() => onDevice(s.internet!.placed)} onGrab={grab(s.internet.placed.node)} transform={at(s.internet.at)}>
              <rect x={-40} y={-22} width={80} height={s.internet.labels ? 78 : 44} fill="transparent" />
              {ring(s.internet.placed.node)}
              {internetArt}
            </Control>
          </g>
        )}
        {s.devices.filter((d) => d.faded === faded).map(({ placed: p, at: d, labels }) => (
          <g key={p.node.key} role="listitem" {...level}>
            <Control off={faded && !!onGrab} label={name(p.node)} current={picked === p.node.key} onActivate={() => onDevice(p)} onGrab={grab(p.node)} transform={at(d)}>
              <rect x={-40} y={-22} width={80} height={labels ? 78 : 44} fill="transparent" />
              {ring(p.node)}
              {/* Cut off by the Black hole: greyed, with its own group's mark (#180). */}
              <g style={p.node.dim ? GREYED : undefined}>
                <DeviceArt node={p.node} labels={labels} mark={mark(p.node)} />
              </g>
            </Control>
            <Badge badge={s.badges.get(p.node.key)} />
            {p.node.elsewhere?.map((e) => <Badge key={e.parent.key} badge={s.badges.get(elsewhereKey(p.node, e.parent))} />)}
          </g>
        ))}
        {s.hubs.filter((h) => h.faded === faded).map(({ placed: p, at: h, shape, ifaces, selected: isSelected, labels }) => (
          <g key={p.node.key} role="listitem" {...level}>
            <Badge badge={s.badges.get(p.node.key)} />
            <Control off={faded && !!onGrab} label={name(p.node)} current={isSelected} onActivate={() => onHub(p)} onGrab={grab(p.node)} transform={at(h)}>
              <rect x={-shape.w / 2 - 10} y={-shape.h / 2 - 10} width={shape.w + 20} height={labelDrop(shape) + shape.h / 2 + (labels ? 36 : 10)} fill="transparent" />
              {/* Waiting for trust: greyed, disc, interfaces and name, with no mark (#175); in the Black hole, greyed with its mark (#180). */}
              <g style={p.node.dim ? GREYED : undefined}>
                <HubArt node={p.node} shape={shape} selected={isSelected} ifaces={ifaces} />
                {labels && <HubLabel node={p.node} shape={shape} reach={reach(p.node)} mark={p.node.apart === 'black_hole' || (p.node.apart && !p.node.dim) ? mark(p.node) : undefined} />}
              </g>
              {ticks && p.node.trusted && !p.node.dim && <TrustedTick shape={shape} />}
            </Control>
          </g>
        ))}
      </>
    )
  }
  return (
    <svg width={size.w} height={size.h} className="absolute inset-0">
      {under}
      <g aria-hidden="true" pointerEvents="none">
        {s.lines.map((l) => (
          <line key={l.key} x1={l.from.x} y1={l.from.y} x2={l.to.x} y2={l.to.y} stroke={l.stroke} strokeWidth={l.width} strokeLinecap="round" strokeDasharray={l.attach.unknown ? `${3 * l.k} ${6 * l.k}` : undefined} opacity={l.opacity} style={l.greyed ? GREYED : undefined} />
        ))}
      </g>
      <g role="list" aria-label="Network">
        {items(true)}
        {items(false)}
      </g>
    </svg>
  )
}

/** An item as a control: a tap, Enter or Space activates it. */
function Control({ label, current, off, onActivate, onGrab, transform, children }: { label: string; current?: boolean; off?: boolean; onActivate: () => void; onGrab?: () => void; transform: string; children: ReactNode }) {
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== 'Enter' && e.key !== ' ') return
    e.preventDefault()
    onActivate()
  }
  return (
    <g role="button" tabIndex={off ? -1 : 0} aria-label={label} aria-disabled={off || undefined} aria-current={current ? 'true' : undefined} transform={transform} onClick={onActivate} onPointerDown={onGrab} onKeyDown={onKeyDown} className="cursor-pointer outline-none focus-visible:[&>rect:first-child]:stroke-blue-600">
      {children}
    </g>
  )
}

function Badge({ badge }: { badge?: BadgeDrawn }) {
  if (!badge) return null
  return (
    <g transform={`translate(${badge.x},${badge.y}) scale(${badge.k})`} pointerEvents="none">
      {badge.unknown ? (
        <g role="img" aria-label="Connection unknown">
          <circle r={9} fill="white" stroke="#94a3b8" />
          <text y={4} textAnchor="middle" fontSize={12} fontWeight={700} fill="#475569">?</text>
        </g>
      ) : badge.signal !== undefined ? <SignalBadge dbm={badge.signal} /> : <SpeedBadge mbps={badge.speed!} />}
    </g>
  )
}
