// PROTOTYPE (#161), throwaway: how each item is drawn on the star-of-hubs map, centred on 0,0 at full
// size (the map scales it). A known model has a look of its own; anything else is drawn plainly.
// Ports with something on them are coloured: the internet's blue, the uplink's light blue, any other
// green, one with an open anomaly orange. An inferred switch, which nobody has seen, is a hollow ring
// with a fork in it and its name in grey italics: no dashed outline. Two variants (layout.ts, `Variant`):
// `ports`, a panel with its port squares, each line drawn from its own square; `interfaces`, every
// hub round, with a numbered circle on its rim for each port in use, turned towards what it leads to.
// Unused ports get no circle: they lead nowhere, so they have no direction to sit in, and sixteen of
// them would crowd the rim.
import { GROUPS, type Attach, type Item } from './data'
import { IFACE, PORT, shapeOf, type Shape, type Variant } from './layout'

export const ATTENTION = '#f97316'

type Look = { body: string; stroke: string; port: string; label: string; rounded: number }
const LOOK: Record<string, Look> = {
  'wrenway-box': { body: '#4c1d95', stroke: '#2e1065', port: '#1e1b4b', label: '#ede9fe', rounded: 7 },
  'example-gs16': { body: '#1f2937', stroke: '#111827', port: '#0b1220', label: '#e5e7eb', rounded: 4 },
  'example-gs8': { body: '#e5e7eb', stroke: '#9ca3af', port: '#374151', label: '#111827', rounded: 4 },
  generic: { body: '#f1f5f9', stroke: '#94a3b8', port: '#475569', label: '#0f172a', rounded: 6 },
}

const FILL = { wan: '#3b82f6', uplink: '#38bdf8', linked: '#10b981', attention: ATTENTION }

/** Text's rough width, for centring what sits next to it. */
export const textWidth = (text: string, size: number, bold = false) => text.length * size * (bold ? 0.6 : 0.55)

/** The halo that lets a label sit over the lines running under it. */
const HALO = { paintOrder: 'stroke', stroke: '#f1f5f9', strokeWidth: 4, strokeLinejoin: 'round' } as const

/** Which of a hub's ports have something on them, and how. */
export function portStates(item: Item, uplink?: number): Map<number, keyof typeof FILL> {
  const used = new Map<number, keyof typeof FILL>()
  for (const a of item.children) if (a.port !== undefined) used.set(a.port, a.anomaly ? 'attention' : 'linked')
  if (uplink !== undefined) used.set(uplink, 'uplink')
  if (item.wan !== undefined) used.set(item.wan, 'wan')
  return used
}

/** An interface circle: a port in use, on a round hub's rim, from its centre at full size. */
export type Iface = { port: number; x: number; y: number }

/**
 * A hub, in two layers round its lines: `body` under them, `top` over them. With `ports`, a panel's
 * body is its case and its top the port squares, so each line shows from its own port across the case;
 * an access point or an inferred switch is all top, so lines end under it. With `interfaces`, every
 * hub is all top, its lines ending at its rim on the interface circles.
 */
export function HubArt({ item, uplink, selected, variant, upright, layer, ifaces = [] }: { item: Item; uplink?: number; selected: boolean; variant: Variant; upright: boolean; layer: "body" | "top"; ifaces?: Iface[] }) {
  const shape = shapeOf(item, variant, upright)
  const { w, h } = shape
  const stroke = item.anomaly ? ATTENTION : undefined
  const look = LOOK[item.model ?? 'generic'] ?? LOOK.generic
  const used = portStates(item, uplink)

  if (shape.round !== undefined) {
    if (layer === 'body') return null
    const r = shape.round
    const puck = item.model === 'example-ap-puck'
    const fill = item.kind === 'ap' ? (puck ? 'white' : LOOK.generic.body) : look.body
    return (
      <>
        {selected && <circle r={r + IFACE + 4} fill="none" stroke="#2563eb" strokeWidth={2.5} />}
        <circle r={r} fill={fill} stroke={stroke ?? (item.kind === 'ap' ? '#94a3b8' : look.stroke)} strokeWidth={stroke ? 2.5 : 1} />
        {item.kind === 'ap' && puck && <circle r={r - 8} fill="none" stroke="#38bdf8" strokeWidth={3} />}
        {item.kind === 'ap' && !puck && <text y={5} textAnchor="middle" fontSize={14}>📶</text>}
        {ifaces.map((f) => {
          const state = used.get(f.port) ?? 'linked'
          return (
            <g key={f.port} transform={`translate(${f.x},${f.y})`}>
              <circle r={IFACE} fill={FILL[state]} stroke="white" strokeWidth={1.2} />
              <text y={2.9} textAnchor="middle" fontSize={8} fontWeight={700} fill="white">{f.port}</text>
            </g>
          )
        })}
      </>
    )
  }

  const ring = selected ? <rect x={-w / 2 - 5} y={-h / 2 - 5} width={w + 10} height={h + 10} rx={item.kind === 'ap' || item.kind === 'inferred' ? (h + 10) / 2 : 9} fill="none" stroke="#2563eb" strokeWidth={2.5} /> : null
  if (item.kind === 'router' || item.kind === 'switch') {
    if (layer === 'body') return <rect x={-w / 2} y={-h / 2} width={w} height={h} rx={look.rounded} fill={look.body} stroke={stroke ?? look.stroke} strokeWidth={stroke ? 2.5 : 1} />
    return (
      <>
        {ring}
        {[...shape.ports].map(([port, p]) => {
          const state = used.get(port)
          return (
            <g key={port}>
              <rect x={p.x - PORT / 2} y={p.y - PORT / 2} width={PORT} height={PORT} rx={2} fill={state ? FILL[state] : look.port} />
              <text x={p.x} y={p.y + 3} textAnchor="middle" fontSize={8} fill={state ? 'white' : look.label} fillOpacity={state ? 1 : 0.6}>
                {port}
              </text>
            </g>
          )
        })}
      </>
    )
  }
  if (layer === 'body') return null
  if (item.kind === 'ap') {
    if (item.model === 'example-ap-puck')
      return (
        <>
          {ring}
          <circle r={w / 2} fill="white" stroke={stroke ?? '#94a3b8'} strokeWidth={stroke ? 2.5 : 1} />
          <circle r={w / 2 - 8} fill="none" stroke="#38bdf8" strokeWidth={3} />
        </>
      )
    return (
      <>
        {ring}
        <rect x={-w / 2} y={-h / 2} width={w} height={h} rx={6} fill={LOOK.generic.body} stroke={stroke ?? LOOK.generic.stroke} strokeWidth={stroke ? 2.5 : 1} />
        <text y={5} textAnchor="middle" fontSize={14}>📶</text>
      </>
    )
  }
  // An inferred switch: a hollow ring with a fork, nothing anybody has seen.
  return (
    <>
      {ring}
      <circle r={w / 2} fill="#f8fafc" stroke={stroke ?? '#94a3b8'} strokeWidth={1.5} />
      <path d="M0,7 V0 M0,0 L-6,-6 M0,0 L6,-6 M0,0 V-7" fill="none" stroke="#64748b" strokeWidth={1.8} strokeLinecap="round" />
    </>
  )
}

/** How far below a hub's centre its name goes: under its case, or under its interfaces. */
export const labelDrop = (shape: Shape) => shape.h / 2 + (shape.round !== undefined ? IFACE : 0)

/** A hub's name under it, bold; an inferred switch's in grey italics. */
export function HubLabel({ item, shape, caption }: { item: Item; shape: Shape; caption?: string }) {
  const y = labelDrop(shape)
  const inferred = item.kind === 'inferred'
  return (
    <>
      <text y={y + 17} textAnchor="middle" fontSize={12} fontWeight={inferred ? 400 : 700} fontStyle={inferred ? 'italic' : undefined} fill={inferred ? '#64748b' : '#0f172a'} style={HALO}>
        {item.name}
      </text>
      {caption && (
        <text y={y + 31} textAnchor="middle" fontSize={10.5} fill="#475569" style={HALO}>
          {caption}
        </text>
      )}
    </>
  )
}

/** The +N or − beside a hub's name: shows or folds away what hangs off it. */
export function FoldButton({ item, shape, folded, onToggle }: { item: Item; shape: Shape; folded: boolean; onToggle: () => void }) {
  const x = textWidth(item.name, 12, true) / 2 + 16
  return (
    <g
      transform={`translate(${x},${labelDrop(shape) + 13})`}
      onClick={(e) => {
        e.stopPropagation()
        onToggle()
      }}
      style={{ cursor: 'pointer' }}
      role="button"
      aria-label={`${folded ? 'Show' : 'Hide'} what's on ${item.name}`}
    >
      <circle r={16} fill="transparent" />
      <circle r={11} fill="white" stroke="#94a3b8" />
      <text textAnchor="middle" y={folded ? 3.5 : 4.5} fontSize={folded ? 10 : 14} fill="#334155">
        {folded ? `+${item.children.length}` : '−'}
      </text>
    </g>
  )
}

/** A device: its icon, its name and its access group's pill, centred under one another. */
export function DeviceArt({ item, labels }: { item: Item; labels: boolean }) {
  const group = GROUPS[item.group ?? 'untrusted']
  const pill = `${group.icon} ${group.name}`
  const pw = textWidth(pill, 9.5) + 14
  return (
    <g opacity={item.online === false ? 0.45 : 1}>
      <circle r={19} fill="white" stroke="#e2e8f0" />
      <text y={8} textAnchor="middle" fontSize={21}>{item.icon}</text>
      {labels && (
        <>
          <text y={34} textAnchor="middle" fontSize={11} fill="#0f172a" style={HALO}>{item.name}</text>
          <rect x={-pw / 2} y={39} width={pw} height={15} rx={7.5} fill={group.bg} />
          <text y={50} textAnchor="middle" fontSize={9.5} fontWeight={600} fill={group.fg}>{pill}</text>
        </>
      )}
    </g>
  )
}

export function InternetArt({ labels }: { labels: boolean }) {
  return (
    <>
      <circle r={19} fill="#e0f2fe" stroke="#38bdf8" />
      <text y={7} textAnchor="middle" fontSize={20}>🌐</text>
      {labels && <text y={-26} textAnchor="middle" fontSize={12} fontWeight={700} fill="#0f172a" style={HALO}>Internet</text>}
    </>
  )
}

/** A Wi-Fi device's signal, on its line: four bars, filled by strength, and the dBm. */
export function SignalBadge({ dbm }: { dbm: number }) {
  const bars = dbm >= -55 ? 4 : dbm >= -65 ? 3 : dbm >= -75 ? 2 : 1
  const color = bars >= 3 ? '#059669' : bars === 2 ? '#d97706' : '#dc2626'
  return (
    <g transform="translate(-28,-9)">
      <rect width={56} height={18} rx={9} fill="white" stroke="#bae6fd" />
      {[0, 1, 2, 3].map((i) => (
        <rect key={i} x={7 + i * 4.5} y={13 - (i + 1) * 2.4} width={3} height={(i + 1) * 2.4} rx={0.8} fill={i < bars ? color : '#cbd5e1'} />
      ))}
      <text x={27} y={12.5} fontSize={9} fill="#334155">{`−${Math.abs(dbm)}`}</text>
    </g>
  )
}

/** A cable that runs slower than both its ends can: its speed, orange, on the line. */
export function SpeedBadge({ mbit }: { mbit: number }) {
  return (
    <g transform="translate(-20,-9)">
      <rect width={40} height={18} rx={9} fill="#fff7ed" stroke={ATTENTION} />
      <text x={20} y={12.5} textAnchor="middle" fontSize={9.5} fontWeight={700} fill="#9a3412">{mbit >= 1000 ? `${mbit / 1000}G` : `${mbit}M`}</text>
    </g>
  )
}

/** How thick a cable is drawn, by the speed it runs at: 100 Mbit/s thin, 1 Gbit/s, 2.5 Gbit/s, 10 Gbit/s thickest. */
export function cableWidth(a: Attach): number {
  if (a.wifi) return 1.8
  if (!a.speed) return 2.5
  return a.speed >= 10000 ? 7 : a.speed >= 2500 ? 5 : a.speed >= 1000 ? 3 : 1.4
}
