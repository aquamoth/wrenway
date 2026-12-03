// PROTOTYPE (#140), throwaway: how each item is drawn in the wiring scheme. A known model has a
// drawing of its own (the box, the example switches, the example access point); anything else is
// drawn plainly. Two orientations: 'h' puts a panel's ports in a row (cables come from above and
// leave below), 'v' in a column (cables come from the left and leave to the right).
import type { Attach, Item } from './data'
import { GROUPS } from './data'

export type Orientation = 'h' | 'v'
export type Point = { x: number; y: number }

const P = 14 // a port's size
const S = 18 // from one port to the next
const PAD = 8

type Look = { body: string; stroke: string; port: string; label: string; rounded: number }
const LOOK: Record<string, Look> = {
  'wrenway-box': { body: '#4c1d95', stroke: '#2e1065', port: '#1e1b4b', label: '#ede9fe', rounded: 8 },
  'example-gs16': { body: '#1f2937', stroke: '#111827', port: '#0b1220', label: '#e5e7eb', rounded: 4 },
  'example-gs8': { body: '#e5e7eb', stroke: '#9ca3af', port: '#374151', label: '#111827', rounded: 4 },
  generic: { body: '#f1f5f9', stroke: '#94a3b8', port: '#475569', label: '#0f172a', rounded: 6 },
}

/** Where each port sits on a panel, as a column and a row before orientation. */
function grid(item: Item): { cols: number; rows: number; at: (port: number) => [number, number] } {
  const n = item.ports ?? 0
  if (item.kind === 'router') return { cols: n + 0.7, rows: 1, at: (p) => [p - 1 + (p === item.wan ? 0 : 0.7), 0] }
  if (n > 8) return { cols: Math.ceil(n / 2), rows: 2, at: (p) => [Math.floor((p - 1) / 2), (p - 1) % 2] }
  return { cols: n, rows: 1, at: (p) => [p - 1, 0] }
}

export type Geom = {
  w: number
  h: number
  /** Where a cable from above (or the left) lands: the uplink port, or the item's top. */
  up: Point
  /** Where a cable to a child leaves: that port, or the item's bottom. */
  down: (a: Attach) => Point
  /** Port squares, for panels. */
  portBoxes: { port: number; x: number; y: number }[]
}

export function geom(item: Item, o: Orientation): Geom {
  if (item.kind === 'router' || item.kind === 'switch') {
    const g = grid(item)
    const along = g.cols * S + 2 * PAD - (S - P)
    const across = g.rows * S + 2 * PAD - (S - P)
    const [w, h] = o === 'h' ? [along, across] : [across, along]
    const box = (port: number) => {
      const [c, r] = g.at(port)
      return o === 'h' ? { port, x: PAD + c * S, y: PAD + r * S } : { port, x: PAD + r * S, y: PAD + c * S }
    }
    const portBoxes = Array.from({ length: item.ports ?? 0 }, (_, i) => box(i + 1))
    const edgeAt = (port: number, side: 'in' | 'out'): Point => {
      const b = box(port)
      if (o === 'h') return { x: b.x + P / 2, y: side === 'in' ? 0 : h }
      return { x: side === 'in' ? 0 : w, y: b.y + P / 2 }
    }
    const upPort = item.kind === 'router' ? (item.wan ?? 1) : 1
    return { w, h, up: edgeAt(upPort, 'in'), down: (a) => edgeAt(a.port ?? 1, 'out'), portBoxes }
  }
  const [w, h] = item.kind === 'device' ? [84, 74] : item.kind === 'inferred' ? [96, 28] : item.model === 'example-ap-puck' ? [44, 44] : [64, 32]
  const up = o === 'h' ? { x: w / 2, y: 0 } : { x: 0, y: h / 2 }
  const down = () => (o === 'h' ? { x: w / 2, y: h } : { x: w, y: h / 2 })
  return { w, h, up, down, portBoxes: [] }
}

/** The ports of a panel that something is cabled to, and whether that cable has an open anomaly. */
function usedPorts(item: Item, accepted: Set<string>, uplinkAnomaly: boolean) {
  const used = new Map<number, 'linked' | 'anomaly' | 'up' | 'wan'>()
  if (item.kind === 'router') used.set(item.wan ?? 1, 'wan')
  else used.set(1, uplinkAnomaly ? 'anomaly' : 'up')
  for (const a of item.children) if (a.port) used.set(a.port, a.anomaly && !accepted.has(`link:${a.item.id}`) ? 'anomaly' : 'linked')
  return used
}

const PORT_FILL = { linked: '#10b981', up: '#38bdf8', wan: '#3b82f6', anomaly: '#f97316' }

export function ItemSvg({ item, o, x, y, selected, accepted, onSelect, collapsed, onToggle }: { item: Item; o: Orientation; x: number; y: number; selected?: boolean; accepted: Set<string>; onSelect?: (item: Item) => void; collapsed?: number; onToggle?: () => void }) {
  const g = geom(item, o)
  const anomaly = item.anomaly && !accepted.has(`item:${item.id}`)
  const ring = selected ? '#2563eb' : anomaly ? '#f97316' : undefined
  const click = onSelect ? () => onSelect(item) : undefined
  return (
    <g transform={`translate(${x},${y})`} onClick={click} style={{ cursor: click ? 'pointer' : undefined }}>
      {ring && <rect x={-4} y={-4} width={g.w + 8} height={g.h + 8} rx={10} fill="none" stroke={ring} strokeWidth={2.5} />}
      <Body item={item} g={g} o={o} accepted={accepted} />
      {item.kind !== 'device' && (
        <text x={item.kind === 'inferred' ? g.w / 2 : item.kind === 'router' ? g.w : 0} y={item.kind === 'inferred' ? g.h / 2 + 4 : -8} textAnchor={item.kind === 'inferred' ? 'middle' : item.kind === 'router' ? 'end' : 'start'} fontSize={item.kind === 'inferred' ? 11 : 12} fontWeight={600} fill="#0f172a">
          {item.kind === 'inferred' ? `⑂ ${item.name}` : item.name}
        </text>
      )}
      {onToggle && (
        <g
          transform={o === 'h' ? `translate(${g.w + 10},${g.h / 2})` : `translate(${g.w / 2},${g.h + 14})`}
          onClick={(e) => {
            e.stopPropagation()
            onToggle()
          }}
          style={{ cursor: 'pointer' }}
        >
          <circle r={11} fill="white" stroke="#94a3b8" />
          <text textAnchor="middle" y={4} fontSize={collapsed ? 10 : 14} fill="#334155">{collapsed ? `+${collapsed}` : '−'}</text>
        </g>
      )}
    </g>
  )
}

function Body({ item, g, o, accepted }: { item: Item; g: Geom; o: Orientation; accepted: Set<string> }) {
  if (item.kind === 'device') {
    const group = GROUPS[item.group ?? 'untrusted']
    return (
      <g opacity={item.online === false ? 0.5 : 1}>
        {/* Its icon, its name and its access group, centred under one another; the cable lands on the icon. */}
        <rect width={g.w} height={g.h} fill="transparent" />
        <text x={g.w / 2} y={32} textAnchor="middle" fontSize={24}>{item.icon}</text>
        <text x={g.w / 2} y={52} textAnchor="middle" fontSize={11} fill="#0f172a">{item.name}</text>
        <rect x={g.w / 2 - 26} y={58} width={52} height={15} rx={7.5} fill={group.color} />
        <text x={g.w / 2} y={69} textAnchor="middle" fontSize={9.5} fill="white">{group.name}</text>
      </g>
    )
  }
  if (item.kind === 'inferred') return <rect width={g.w} height={g.h} rx={14} fill="#f8fafc" stroke="#94a3b8" strokeDasharray="4 3" />
  if (item.kind === 'ap') {
    if (item.model === 'example-ap-puck')
      return (
        <>
          <circle cx={g.w / 2} cy={g.h / 2} r={g.w / 2} fill="white" stroke="#94a3b8" />
          <circle cx={g.w / 2} cy={g.h / 2} r={g.w / 2 - 8} fill="none" stroke="#38bdf8" strokeWidth={3} />
        </>
      )
    return (
      <>
        <rect width={g.w} height={g.h} rx={6} fill={LOOK.generic.body} stroke={LOOK.generic.stroke} />
        <text x={g.w / 2} y={21} textAnchor="middle" fontSize={14}>📶</text>
      </>
    )
  }
  const look = LOOK[item.model ?? 'generic'] ?? LOOK.generic
  const used = usedPorts(item, accepted, false)
  return (
    <>
      <rect width={g.w} height={g.h} rx={look.rounded} fill={look.body} stroke={look.stroke} />
      {item.kind === 'router' && o === 'h' && <line x1={PAD + S + 2} x2={PAD + S + 2} y1={4} y2={g.h - 4} stroke={look.label} strokeOpacity={0.4} />}
      {item.kind === 'router' && o === 'v' && <line y1={PAD + S + 2} y2={PAD + S + 2} x1={4} x2={g.w - 4} stroke={look.label} strokeOpacity={0.4} />}
      {g.portBoxes.map((b) => {
        const state = used.get(b.port)
        return (
          <g key={b.port}>
            <rect x={b.x} y={b.y} width={P} height={P} rx={2} fill={state ? PORT_FILL[state] : look.port} />
            <text x={b.x + P / 2} y={b.y + P / 2 + 3} textAnchor="middle" fontSize={8} fill={state ? 'white' : look.label} fillOpacity={state ? 1 : 0.6}>
              {item.kind === 'router' && b.port === item.wan ? 'W' : b.port}
            </text>
          </g>
        )
      })}
    </>
  )
}

/** The cable, Wi-Fi or inferred link from a parent's point to a child's, with an elbow halfway. */
export function Edge({ from, to, o, a, accepted, mid }: { from: Point; to: Point; o: Orientation; a: Attach; accepted: Set<string>; mid?: number }) {
  const d = o === 'v' ? `M${from.x},${from.y} H${mid ?? (from.x + to.x) / 2} V${to.y} H${to.x}` : `M${from.x},${from.y} V${(from.y + to.y) / 2} H${to.x} V${to.y}`
  const anomaly = a.anomaly && !accepted.has(`link:${a.item.id}`)
  const stroke = anomaly ? '#f97316' : a.wifi ? '#38bdf8' : '#94a3b8'
  const dash = a.wifi ? '2 4' : a.unconfirmed ? '6 4' : undefined
  return <path d={d} fill="none" stroke={stroke} strokeWidth={cableWidth(a)} strokeDasharray={dash} strokeLinecap="round" />
}

export function InternetSvg({ x, y, onSelect }: { x: number; y: number; onSelect?: () => void }) {
  return (
    <g transform={`translate(${x},${y})`} onClick={onSelect} style={{ cursor: onSelect ? 'pointer' : undefined }}>
      <circle cx={18} cy={18} r={18} fill="#e0f2fe" stroke="#38bdf8" />
      <text x={18} y={24} textAnchor="middle" fontSize={18}>🌐</text>
      <text x={18} y={-6} textAnchor="middle" fontSize={12} fontWeight={600} fill="#0f172a">Internet</text>
    </g>
  )
}

/** A Wi-Fi device's signal, drawn on its wire: four bars, filled by strength, and the dBm. */
export function SignalBadge({ x, y, dbm }: { x: number; y: number; dbm: number }) {
  const bars = dbm >= -55 ? 4 : dbm >= -65 ? 3 : dbm >= -75 ? 2 : 1
  const color = bars >= 3 ? '#059669' : bars === 2 ? '#ca8a04' : '#dc2626'
  return (
    <g transform={`translate(${x - 30},${y - 9})`}>
      <rect width={60} height={18} rx={9} fill="white" stroke="#bae6fd" />
      {[0, 1, 2, 3].map((i) => (
        <rect key={i} x={8 + i * 5} y={13 - (i + 1) * 2.5} width={3.5} height={(i + 1) * 2.5} rx={1} fill={i < bars ? color : '#cbd5e1'} />
      ))}
      <text x={32} y={13} fontSize={9} fill="#334155">{dbm}</text>
    </g>
  )
}

/** How thick a cable is drawn, by the speed it runs at: 100 Mbit/s thin, 1 Gbit/s, 2.5 Gbit/s, 10 Gbit/s thickest. */
export function cableWidth(a: Attach): number {
  if (a.wifi || !a.speed) return 2
  return a.speed >= 10000 ? 6.5 : a.speed >= 2500 ? 5 : a.speed >= 1000 ? 3 : 1.5
}

const speedText = (mbit: number) => (mbit >= 1000 ? `${mbit / 1000}G` : `${mbit}M`)

/** A cable that runs slower than both its ends can: its speed on the wire. */
export function SpeedBadge({ x, y, a }: { x: number; y: number; a: Attach }) {
  return (
    <g transform={`translate(${x - 22},${y - 9})`}>
      <rect width={44} height={18} rx={9} fill="#fff7ed" stroke="#f97316" />
      <text x={22} y={13} textAnchor="middle" fontSize={10} fontWeight={600} fill="#9a3412">{speedText(a.speed ?? 0)}</text>
    </g>
  )
}
