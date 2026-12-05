// PROTOTYPE (#161), throwaway: how each item is drawn on the star-of-hubs map, centred on 0,0 at full
// size (the map scales it). Every router, switch and access point is round, with what it is drawn on
// its disc (a known model in its own colours) and a numbered circle on its rim for each port in use,
// turned towards what it leads to. Unused ports get no circle on the map: they lead nowhere, so they
// have no direction to sit in, and sixteen of them would crowd the rim; the hub's sheet shows every
// port on its front panel (`PortPanel`). A port's colour is its link's state, nothing else: dark free,
// green in use, orange with an anomaly (a slow cable, say). The way to the internet needs no colour: the
// lines show it, and the internet's port has a globe on the front panel. Speed is the line's thickness.
// An item with one port only shows no number on it. An inferred switch, which nobody has seen, is a
// hollow ring with a fork in it and its name in grey italics: no dashed outline.
import { GROUPS, type Attach, type Item } from './data'
import { IFACE, panelOf, PORT, shapeOf, type Shape } from './layout'

export const ATTENTION = '#f97316'

type Look = { body: string; stroke: string; port: string; label: string; rounded: number }
const LOOK: Record<string, Look> = {
  'wrenway-box': { body: '#4c1d95', stroke: '#2e1065', port: '#1e1b4b', label: '#ede9fe', rounded: 7 },
  'example-gs16': { body: '#1f2937', stroke: '#111827', port: '#0b1220', label: '#e5e7eb', rounded: 4 },
  'example-gs8': { body: '#e5e7eb', stroke: '#9ca3af', port: '#374151', label: '#111827', rounded: 4 },
  generic: { body: '#f1f5f9', stroke: '#94a3b8', port: '#475569', label: '#0f172a', rounded: 6 },
}

// A port's colour says one thing, its link's state: green in use as it should be, orange with an anomaly.
const FILL = { linked: '#10b981', attention: ATTENTION }

/** Text's rough width, for centring what sits next to it. */
export const textWidth = (text: string, size: number, bold = false) => text.length * size * (bold ? 0.6 : 0.55)

/** The halo that lets a label sit over the lines running under it. */
const HALO = { paintOrder: 'stroke', stroke: '#f1f5f9', strokeWidth: 4, strokeLinejoin: 'round' } as const

/** Which of a hub's ports have something on them, and how. */
export function portStates(item: Item, uplink?: number): Map<number, keyof typeof FILL> {
  const used = new Map<number, keyof typeof FILL>()
  for (const a of item.children) if (a.port !== undefined) used.set(a.port, a.anomaly ? 'attention' : 'linked')
  for (const port of [uplink, item.wan]) if (port !== undefined) used.set(port, 'linked')
  return used
}

/** An interface circle: a port in use, on a round hub's rim, from its centre at full size. */
export type Iface = { port: number; x: number; y: number }

/** A hub's disc and pictogram: its model's colours where we know the model, a plain look otherwise. */
type Disc = { fill: string; stroke: string; ink: string; box: string; dots: string }
const DISC: Record<string, Disc> = {
  'wrenway-box': { fill: '#4c1d95', stroke: '#2e1065', ink: '#ede9fe', box: '#2e1065', dots: '#a78bfa' },
  'example-gs16': { fill: '#1f2937', stroke: '#111827', ink: '#9ca3af', box: '#0b1220', dots: '#9ca3af' },
  'example-gs8': { fill: '#e5e7eb', stroke: '#9ca3af', ink: '#6b7280', box: '#f8fafc', dots: '#374151' },
  generic: { fill: '#f1f5f9', stroke: '#94a3b8', ink: '#64748b', box: '#ffffff', dots: '#64748b' },
}

/** Radio waves rising from a dot, `k` across, centred on 0,0: what has a Wi-Fi radio of its own. */
function Waves({ k, color, width }: { k: number; color: string; width: number }) {
  const arc = (q: number) => `M${-q},${k * 0.25} A${q},${q} 0 0 1 ${q},${k * 0.25}`
  return (
    <g stroke={color} strokeWidth={width} fill="none" strokeLinecap="round">
      <path d={arc(k * 0.42)} />
      <path d={arc(k * 0.7)} />
      <path d={arc(k)} />
      <circle cy={k * 0.42} r={width * 0.95} fill={color} stroke="none" />
    </g>
  )
}

/**
 * What a hub is, drawn inside its disc, bold enough to read when the focus shrinks it. Aerials and radio
 * waves only on what has a Wi-Fi radio of its own: an access point is radio waves (the example puck its
 * own white puck and blue ring, with the waves in it); a router is a box of its ports under four arrows,
 * one each way, with two aerials only if it has Wi-Fi; a switch is a wide box of ports, as many across as
 * its model has, under two arrows, one each way. The glyph keeps within the inner two thirds, clear of
 * the interfaces.
 */
function Pictogram({ item, r }: { item: Item; r: number }) {
  const d = DISC[item.model ?? 'generic'] ?? DISC.generic
  if (item.kind === 'ap') {
    if (item.model === 'example-ap-puck')
      return (
        <>
          <circle r={r * 0.6} fill="none" stroke="#38bdf8" strokeWidth={2.6} />
          <Waves k={r * 0.34} color="#0ea5e9" width={2} />
        </>
      )
    return <Waves k={r * 0.62} color="#0ea5e9" width={2.4} />
  }
  if (item.kind === 'router') {
    const w = r * 1.1
    const h = r * 0.4
    const n = item.ports ?? 4
    const top = r * 0.08
    // Four arrows from the middle, one each way: it sends traffic on wherever it goes.
    const a = r * 0.24
    const cy = top - a - 3
    const head = 2.6
    const arrow = (dx: number, dy: number) => {
      const [tx, ty] = [dx * a, cy + dy * a]
      const [px, py] = [-dy * head, dx * head]
      return `M${dx * 2},${cy + dy * 2} L${tx},${ty} M${tx - dx * head + px},${ty - dy * head + py} L${tx},${ty} L${tx - dx * head - px},${ty - dy * head - py}`
    }
    return (
      <>
        {item.radio && (
          <g stroke={d.ink} strokeWidth={2} strokeLinecap="round">
            <line x1={-w * 0.34} y1={top + 1} x2={-w * 0.44} y2={top - r * 0.5} />
            <line x1={w * 0.34} y1={top + 1} x2={w * 0.44} y2={top - r * 0.5} />
          </g>
        )}
        <path d={[arrow(1, 0), arrow(-1, 0), arrow(0, 1), arrow(0, -1)].join(' ')} stroke={d.ink} strokeWidth={1.9} strokeLinecap="round" strokeLinejoin="round" fill="none" />
        <rect x={-w / 2} y={top} width={w} height={h} rx={3} fill={d.box} stroke={d.ink} strokeWidth={1.6} />
        {Array.from({ length: n }, (_, i) => (
          <rect key={i} x={-w / 2 + 4 + i * ((w - 8) / n) + 0.8} y={top + h / 2 - 1.7} width={(w - 8) / n - 1.6} height={3.4} rx={0.6} fill={d.dots} />
        ))}
      </>
    )
  }
  // A switch: a wide box of ports, in its model's rows.
  const n = item.ports ?? 8
  const rows = n > 8 ? 2 : 1
  const cols = Math.min(8, Math.ceil(n / rows))
  const w = r * 1.3
  const h = rows === 2 ? r * 0.55 : r * 0.38
  const cell = (w - 6) / cols
  // Two arrows over the box, one each way, so it doesn't read as a keyboard: traffic passes through.
  const top = -h / 2 + r * 0.16
  const ay = top - r * 0.16
  const ax = w * 0.3
  return (
    <>
      <g stroke={d.ink} strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" fill="none">
        <path d={`M${-ax},${ay - 4} H${ax} M${ax - 4},${ay - 8} L${ax},${ay - 4} L${ax - 4},${ay}`} />
        <path d={`M${ax},${ay - r * 0.22 - 4} H${-ax} M${-ax + 4},${ay - r * 0.22 - 8} L${-ax},${ay - r * 0.22 - 4} L${-ax + 4},${ay - r * 0.22}`} />
      </g>
      <rect x={-w / 2} y={top} width={w} height={h} rx={3} fill={d.box} stroke={d.ink} strokeWidth={1.6} />
      {Array.from({ length: rows * cols }, (_, i) => (
        <rect key={i} x={-w / 2 + 3 + (i % cols) * cell + 0.7} y={top + 3 + Math.floor(i / cols) * ((h - 6) / rows) + 0.6} width={cell - 1.4} height={(h - 6) / rows - 1.2} rx={0.5} fill={d.dots} />
      ))}
    </>
  )
}

/**
 * A hub, round: its disc with what it is drawn on it, and a numbered circle on its rim for each port
 * in use, turned towards what it leads to (`ifaces`); an inferred switch is a hollow ring with a fork.
 */
export function HubArt({ item, uplink, selected, ifaces = [] }: { item: Item; uplink?: number; selected: boolean; ifaces?: Iface[] }) {
  const shape = shapeOf(item)
  const stroke = item.anomaly ? ATTENTION : undefined
  const used = portStates(item, uplink)
  if (shape.round === undefined) {
    // An inferred switch: a hollow ring with a fork, nothing anybody has seen.
    const r = shape.w / 2
    return (
      <>
        {selected && <circle r={r + 5} fill="none" stroke="#2563eb" strokeWidth={2.5} />}
        <circle r={r} fill="#f8fafc" stroke={stroke ?? '#94a3b8'} strokeWidth={1.5} />
        <path d="M0,7 V0 M0,0 L-6,-6 M0,0 L6,-6 M0,0 V-7" fill="none" stroke="#64748b" strokeWidth={1.8} strokeLinecap="round" />
      </>
    )
  }
  const r = shape.round
  // With one port only, its number says nothing.
  const single = (item.ports ?? 1) === 1
  const d = item.model === 'example-ap-puck' ? { ...DISC.generic, fill: 'white' } : (DISC[item.model ?? 'generic'] ?? DISC.generic)
  return (
    <>
      {selected && <circle r={r + IFACE + 4} fill="none" stroke="#2563eb" strokeWidth={2.5} />}
      <circle r={r} fill={d.fill} stroke={stroke ?? d.stroke} strokeWidth={stroke ? 2.5 : 1} />
      <Pictogram item={item} r={r} />
      {ifaces.map((f) => {
        const state = used.get(f.port) ?? 'linked'
        return (
          <g key={f.port} transform={`translate(${f.x},${f.y})`}>
            <circle r={IFACE} fill={FILL[state]} stroke="white" strokeWidth={1.2} />
            {!single && <text y={2.9} textAnchor="middle" fontSize={8} fontWeight={700} fill="white">{f.port}</text>}
          </g>
        )
      })}
    </>
  )
}

/** A hub's sheet shows it as the map draws it, its disc and what it is, without its interfaces. */
export function HubIcon({ item, size = 48 }: { item: Item; size?: number }) {
  const r = shapeOf(item).round ?? 20
  return (
    <svg width={size} height={size} viewBox={`${-r - 2} ${-r - 2} ${2 * r + 4} ${2 * r + 4}`} aria-hidden="true" className="shrink-0">
      <HubArt item={item} selected={false} />
    </svg>
  )
}

/**
 * A router's, switch's or access point's front panel, for its sheet: every port in numerical order,
 * free ones dark, used ones coloured as on the map (green, or orange with an anomaly), the internet's
 * with a globe in place of its number. A tap on a port selects it, ringed.
 */
export function PortPanel({ item, uplink, selected, onSelect }: { item: Item; uplink?: number; selected?: number; onSelect: (port: number) => void }) {
  const panel = panelOf(item)
  const look = LOOK[item.model ?? 'generic'] ?? LOOK.generic
  const used = portStates(item, uplink)
  // Shown large enough to tap: a 16-port switch fills the sheet's width.
  const scale = Math.min(2.4, 340 / panel.w)
  return (
    <svg width={panel.w * scale} height={panel.h * scale} viewBox={`-2 -2 ${panel.w + 4} ${panel.h + 4}`} className="mx-auto block max-w-full" role="group" aria-label={`${item.name}'s ports`}>
      <rect width={panel.w} height={panel.h} rx={look.rounded} fill={look.body} stroke={item.anomaly ? ATTENTION : look.stroke} strokeWidth={item.anomaly ? 1.5 : 0.8} />
      {[...panel.ports].map(([port, p]) => {
        const state = used.get(port)
        return (
          <g key={port} transform={`translate(${p.x},${p.y})`} onClick={() => onSelect(port)} style={{ cursor: 'pointer' }} role="button" aria-pressed={port === selected} aria-label={`Port ${port}`}>
            {port === selected && <rect x={-PORT / 2 - 2.2} y={-PORT / 2 - 2.2} width={PORT + 4.4} height={PORT + 4.4} rx={3} fill="none" stroke="#2563eb" strokeWidth={1.6} />}
            <rect x={-PORT / 2} y={-PORT / 2} width={PORT} height={PORT} rx={2} fill={state ? FILL[state] : look.port} />
            {port === item.wan ? (
              <g fill="none" stroke="white" strokeWidth={0.9} aria-label="Internet">
                <circle r={4.4} />
                <ellipse rx={1.9} ry={4.4} />
                <path d="M-4.4,0 H4.4 M-3.7,-2.3 H3.7 M-3.7,2.3 H3.7" />
              </g>
            ) : (
              <text y={3} textAnchor="middle" fontSize={8} fill={state ? 'white' : look.label} fillOpacity={state ? 1 : 0.6}>
                {panel.ports.size > 1 && port}
              </text>
            )}
          </g>
        )
      })}
    </svg>
  )
}

/** How far below a hub's centre its name goes: under its interfaces. */
export const labelDrop = (shape: Shape) => shape.h / 2 + (shape.round !== undefined ? IFACE : 0)

/** An item's mark under its name: its access group, or for a hub not trusted yet, Untrusted. Quiet, no pill. */
const markText = (group: string) => `${GROUPS[group].icon} ${GROUPS[group].name}`
const MARK = { fontSize: 9.5, fill: '#64748b' } as const

/** A hub's name under it, bold; an inferred switch's in grey italics. Under it, what it waits for, or Untrusted. */
export function HubLabel({ item, shape, caption, untrusted }: { item: Item; shape: Shape; caption?: string; untrusted?: boolean }) {
  const y = labelDrop(shape)
  const inferred = item.kind === 'inferred'
  return (
    <>
      <text y={y + 17} textAnchor="middle" fontSize={12} fontWeight={inferred ? 400 : 700} fontStyle={inferred ? 'italic' : undefined} fill={inferred ? '#64748b' : '#0f172a'} style={HALO}>
        {item.name}
      </text>
      {(caption || untrusted) && (
        <text y={y + 30} textAnchor="middle" {...MARK} fontSize={caption ? 10.5 : MARK.fontSize} style={HALO}>
          {caption ?? markText('untrusted')}
        </text>
      )}
    </>
  )
}

/** Where a hub's name (and the line under it) sits, from its centre, at full size. */
export function hubLabelBox(item: Item, shape: Shape, second?: string): Box {
  const y = labelDrop(shape)
  const w = Math.max(textWidth(item.name, 12, true), second ? textWidth(second, 10.5) : 0)
  return { x0: -w / 2, x1: w / 2, y0: y + 6, y1: y + (second ? 33 : 20) }
}

/** A box, from an item's centre, at full size. */
export type Box = { x0: number; x1: number; y0: number; y1: number }

/** A device's icon, then (when labels show) its name and its group under it. */
export function deviceBoxes(item: Item, labels: boolean): Box[] {
  const icon = { x0: -19, x1: 19, y0: -19, y1: 19 }
  if (!labels) return [icon]
  const w = Math.max(textWidth(item.name, 11.5, true), textWidth(markText(item.group ?? 'untrusted'), MARK.fontSize) + 4)
  return [icon, { x0: -w / 2, x1: w / 2, y0: 23, y1: 50 }]
}

/** A device: its icon, its name, and its access group quietly under it. */
export function DeviceArt({ item, labels }: { item: Item; labels: boolean }) {
  return (
    <g opacity={item.online === false ? 0.45 : 1}>
      <circle r={19} fill="white" stroke="#e2e8f0" />
      <text y={8} textAnchor="middle" fontSize={21}>{item.icon}</text>
      {labels && (
        <>
          <text y={35} textAnchor="middle" fontSize={11.5} fontWeight={600} fill="#0f172a" style={HALO}>{item.name}</text>
          <text y={47} textAnchor="middle" {...MARK} style={HALO}>{markText(item.group ?? 'untrusted')}</text>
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
    <g transform="translate(-25,-9)">
      <rect width={50} height={18} rx={9} fill="white" stroke="#bae6fd" />
      {[0, 1, 2, 3].map((i) => (
        <rect key={i} x={6.5 + i * 4.2} y={13 - (i + 1) * 2.4} width={3} height={(i + 1) * 2.4} rx={0.8} fill={i < bars ? color : '#cbd5e1'} />
      ))}
      <text x={25.5} y={12.5} fontSize={9} fill="#334155">{`−${Math.abs(dbm)}`}</text>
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
