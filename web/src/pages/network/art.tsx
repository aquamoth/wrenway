// How each item is drawn on the network map, centred on 0,0 at full size (the map scales it), as the
// #161 prototype settled. Every router, switch and access point is a round hub: what it is drawn on
// its disc, and a numbered interface circle on its rim for each port in use (scene.ts places them).
// An interface's colour is its link's state, nothing else: green in use, orange with an anomaly. The
// router's USB with a phone on it has a circle too, with the USB sign (#507). An item with one port shows no number on
// it. An inferred switch, which nobody has seen, is a hollow ring with a fork in it, and how
// many devices are behind it in grey italics. A switch's own anomaly is an orange outline round its disc.
// A hub's sheet shows the same disc beside its name, without its interfaces (`HubDisc`, #176).
//
// A label sits over the lines running under it on a halo of the page's grey. A device's name is
// semibold, with its access group under it as a quiet mark (its icon and name, small and grey; its
// words orange while it is still on an old IP, #321); a
// hub's name is bold, with the dot before it that says whether it is reachable (`ReachDot`), and the
// quiet mark of its group under it while it is apart in the Black hole. One that waits for trust
// (`dim`, #175) is greyed (`GREYED`), disc, interfaces and name, its line too, with no mark: the grey
// says it. First boot puts a green tick on one the owner trusted, which waited for Trust since it was reached over Wi-Fi (`TrustedTick`, #203).
import { BAR_COLOUR, bars, dbmText } from '../../devices/signal'
import { DeviceIcon } from '../../devices/DeviceIcon'
import { GroupIcon } from '../../groups/GroupIcon'
import { Icon } from '../../icons/Icon'
import { USB_ICON, type Marked } from '../../wan/internet'
import { discOf } from './models'
import { DEVICE_LABEL, dotted, HUB_LABEL, hubLabel, labelDrop, MARK, markWidth, textWidth, type Iface, type Mark } from './scene'
import { ATTENTION, cablePorts, connectionColour, GREEN, ICON, IFACE, isNumbered, RED, shapeOf, WIFI, type Shape } from './shapes'
import { speedSaid, speedText } from './speed'
import type { Node } from './tree'
import { WREN } from './wren'

/** Whether something is reachable now, or `unknown` while this page can't tell. */
export type Reach = 'reachable' | 'unreachable' | 'unknown'

/** The selected hub's ring. */
export const SELECTED = '#2563eb'
const INK = '#0f172a'
const QUIET = '#64748b'
/** A mark that asks for something: a device still on an old IP (#321). */
const WARN = '#c2410c'

/** The halo that lets a label sit over the lines running under it. */
const HALO = { paintOrder: 'stroke', stroke: '#f1f5f9', strokeWidth: 4, strokeLinejoin: 'round' } as const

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
 * What a hub is, drawn inside its disc, bold enough to read when the focus shrinks it, within about
 * the inner two thirds, clear of the interfaces. The router is always the Wrenway logo (a purple
 * wren); an access point radio waves (a puck its ring with the waves in it); a switch a wide box of
 * ports, as many across as it has, under two arrows going opposite ways, so it doesn't read as a
 * keyboard: traffic passes through.
 */
function Pictogram({ node, r }: { node: Node; r: number }) {
  const d = discOf(node)
  if (node.kind === 'appliance') return <path d={WREN} fill={d.ink} fillRule="evenodd" transform={`scale(${r})`} />
  if (node.kind === 'access_point') {
    if (d.puck)
      return (
        <>
          <circle r={r * 0.6} fill="none" stroke={WIFI} strokeWidth={2.6} />
          <Waves k={r * 0.34} color="#0ea5e9" width={2} />
        </>
      )
    return <Waves k={r * 0.62} color="#0ea5e9" width={2.4} />
  }
  const n = cablePorts(node) || 8
  const rows = n > 8 ? 2 : 1
  const cols = Math.min(8, Math.ceil(n / rows))
  const w = r * 1.3
  const h = rows === 2 ? r * 0.55 : r * 0.38
  const cell = (w - 6) / cols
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

/** A hub: its disc, what it is drawn on it, and its interfaces; an inferred switch is a hollow ring with a fork. */
export function HubArt({ node, shape, selected, ifaces }: { node: Node; shape: Shape; selected: boolean; ifaces: Iface[] }) {
  const attention = node.attention ? ATTENTION : undefined
  if (shape.round === undefined) {
    const r = shape.w / 2
    return (
      <>
        {selected && <circle r={r + 5} fill="none" stroke={SELECTED} strokeWidth={2.5} />}
        <circle r={r} fill="#f8fafc" stroke={attention ?? '#94a3b8'} strokeWidth={attention ? 2.5 : 1.5} />
        <path d="M0,7 V0 M0,0 L-6,-6 M0,0 L6,-6 M0,0 V-7" fill="none" stroke={QUIET} strokeWidth={1.8} strokeLinecap="round" />
      </>
    )
  }
  const r = shape.round
  const d = discOf(node)
  // With one port for a cable only, its number says nothing.
  const numbered = isNumbered(node)
  return (
    <>
      {selected && <circle r={r + IFACE + 4} fill="none" stroke={SELECTED} strokeWidth={2.5} />}
      <circle r={r} fill={d.fill} stroke={attention ?? d.stroke} strokeWidth={attention ? 2.5 : (d.ring ?? 1)} />
      <Pictogram node={node} r={r} />
      {ifaces.map((f) => (
        <g key={f.port} transform={`translate(${f.x},${f.y})`}>
          <circle r={IFACE} fill={f.down ? RED : f.attention ? ATTENTION : GREEN} stroke="white" strokeWidth={1.2} />
          {f.usb && (
            <g color="white">
              <Icon name={USB_ICON} fallback={USB_ICON} size={12} x={-6} y={-6} />
            </g>
          )}
          {numbered && !f.usb && (
            <text y={2.9} textAnchor="middle" fontSize={8} fontWeight={700} fill="white">
              {f.port}
            </text>
          )}
        </g>
      ))}
    </>
  )
}

/** How something nobody trusted yet is greyed, its colour taken away and faded (as the #161 prototype settled). */
export const GREYED = { opacity: 0.4, filter: 'grayscale(1)' } as const

/**
 * A hub as its sheet shows it, beside its name (#176): the map's disc and what is drawn on it, with its
 * own anomaly's orange outline, but without its interfaces; greyed while nobody trusted it. `label`
 * says what it is, as the picture does, and that it isn't trusted yet, as the greying does.
 */
export function HubDisc({ node, label, greyed, size = 48 }: { node: Node; label: string; greyed?: boolean; size?: number }) {
  const shape = shapeOf(node)
  // Room round the disc for the outline an anomaly draws.
  const half = shape.w / 2 + 2
  return (
    <svg role="img" aria-label={label} width={size} height={size} viewBox={`${-half} ${-half} ${2 * half} ${2 * half}`} className="shrink-0" style={greyed ? GREYED : undefined}>
      <HubArt node={node} shape={shape} selected={false} ifaces={[]} />
    </svg>
  )
}

const DOT: Record<Reach, { color: string; label: string }> = {
  reachable: { color: GREEN, label: 'Reachable' },
  unreachable: { color: '#ef4444', label: 'Not reachable' },
  unknown: { color: '#cbd5e1', label: 'Unknown' },
}

/** The dot that says whether something the household's network depends on is reachable: green, red, or grey while nobody can tell. The dot is its state, so there is no status line. */
export function ReachDot({ reach, x, y }: { reach: Reach; x: number; y: number }) {
  const { color, label } = DOT[reach]
  return <circle role="img" aria-label={label} cx={x} cy={y} r={4} fill={color} stroke="#f1f5f9" strokeWidth={1.5} />
}

/** A hub's name under it, bold, the dot before it; an inferred switch's count of devices in grey italics, with no dot; the quiet mark of a group it is apart in under it. */
export function HubLabel({ node, shape, reach, mark }: { node: Node; shape: Shape; reach: Reach; mark?: Mark }) {
  const inferred = node.kind === 'inferred_switch'
  const y = labelDrop(shape)
  const text = hubLabel(node)
  const w = textWidth(text, HUB_LABEL.size, !inferred)
  return (
    <>
      {dotted(node) && <ReachDot reach={reach} x={-w / 2 - HUB_LABEL.dot / 2 - 2} y={y + HUB_LABEL.name - 4} />}
      <text y={y + HUB_LABEL.name} textAnchor="middle" fontSize={HUB_LABEL.size} fontWeight={inferred ? 400 : 700} fontStyle={inferred ? 'italic' : undefined} fill={inferred ? QUIET : INK} style={HALO}>
        {text}
      </text>
      {mark && <QuietMark mark={mark} y={y + HUB_LABEL.mark} />}
    </>
  )
}

/** A device, or a phone on the router's USB: its icon (its own, or the default for a device), or a globe for a phone the home's internet can go over, faded while it is offline, then (when labels show) its name and its group's mark. */
export function DeviceArt({ node, labels, mark }: { node: Node; labels: boolean; mark?: Mark }) {
  return (
    <g opacity={node.online ? 1 : 0.45}>
      {node.connection ? <Globe connection={node.connection} attention={node.attention} /> : (
        <>
          <circle r={ICON} fill="white" stroke={node.attention ? ATTENTION : '#e2e8f0'} strokeWidth={node.attention ? 2.5 : 1} />
          <g color="#475569">
            <DeviceIcon icon={node.icon} likely={node.likely} size={22} x={-11} y={-11} />
          </g>
        </>
      )}
      {labels && (
        <>
          <text y={DEVICE_LABEL.name} textAnchor="middle" fontSize={DEVICE_LABEL.size} fontWeight={600} fill={INK} style={HALO}>
            {node.name}
          </text>
          {mark && <QuietMark mark={mark} y={DEVICE_LABEL.mark} />}
        </>
      )}
    </g>
  )
}

/** A quiet mark, centred, on the baseline `y`: its group's icon on a halo of the page's grey, then its words. */
function QuietMark({ mark, y }: { mark: Mark; y: number }) {
  const x = -markWidth(mark) / 2
  const top = y - MARK * 0.85
  const after = mark.group ? MARK + 2 : 0
  return (
    <g color={QUIET}>
      {mark.group && (
        <>
          <rect x={x - 1} y={top - 1} width={MARK + 2} height={MARK + 2} rx={3} fill={HALO.stroke} />
          <GroupIcon id={mark.group} size={MARK} x={x} y={top} />
        </>
      )}
      <text x={x + after} y={y} fontSize={MARK} fill={mark.warn ? WARN : QUIET} fontWeight={mark.warn ? 600 : undefined} style={HALO}>
        {mark.text}
      </text>
    </g>
  )
}

/** One of the home's internet connections: a globe, with its number in the order they are used once there are several (#507). */
function Globe({ connection, attention }: { connection?: Marked; attention?: boolean }) {
  return (
    <>
      <circle r={ICON} fill="#e0f2fe" stroke={connection?.broken && attention ? RED : attention ? ATTENTION : WIFI} strokeWidth={attention ? 2.5 : 1} />
      <text y={7} textAnchor="middle" fontSize={20}>
        🌐
      </text>
      {connection?.number && (
        <g transform={`translate(${ICON * 0.78},${-ICON * 0.78})`}>
          <circle r={IFACE} fill={connectionColour(connection)} stroke="white" strokeWidth={1.2} />
          <text y={2.9} textAnchor="middle" fontSize={8} fontWeight={700} fill="white">
            {connection.number}
          </text>
        </g>
      )}
    </>
  )
}

/** The Internet: a globe, its name under it like everything else's, the dot before it, and then the phone it comes over, where there is no internet cable. */
export function InternetArt({ node, labels, reach }: { node: Node; labels: boolean; reach: Reach }) {
  const w = textWidth('Internet', HUB_LABEL.size, true)
  return (
    <>
      <Globe connection={node.connection} />
      {labels && (
        <>
          <ReachDot reach={reach} x={-w / 2 - HUB_LABEL.dot / 2 - 2} y={DEVICE_LABEL.name - 4} />
          <text y={DEVICE_LABEL.name} textAnchor="middle" fontSize={HUB_LABEL.size} fontWeight={700} fill={INK} style={HALO}>
            Internet
          </text>
          {node.via && <QuietMark mark={{ text: node.via }} y={DEVICE_LABEL.mark} />}
        </>
      )}
    </>
  )
}

/** A Wi-Fi device's signal, on its line: four bars, filled by strength (green, amber, red), and the dBm. */
export function SignalBadge({ dbm }: { dbm: number }) {
  const n = bars(dbm)
  const text = dbmText(dbm)
  return (
    <g role="img" aria-label={`Signal ${text}`} transform="translate(-25,-9)">
      <rect width={50} height={18} rx={9} fill="white" stroke="#bae6fd" />
      {[0, 1, 2, 3].map((i) => (
        <rect key={i} x={6.5 + i * 4.2} y={13 - (i + 1) * 2.4} width={3} height={(i + 1) * 2.4} rx={0.8} fill={i < n ? BAR_COLOUR[n] : '#cbd5e1'} />
      ))}
      <text x={25.5} y={12.5} fontSize={9} fill="#334155">
        {text.replace(' dBm', '')}
      </text>
    </g>
  )
}

/** A cable that runs slower than both its ends can: its speed, orange, on the line. */
export function SpeedBadge({ mbps }: { mbps: number }) {
  return (
    <g role="img" aria-label={`Runs at ${speedSaid(mbps)}, slower than both ends can`} transform="translate(-20,-9)">
      <rect width={40} height={18} rx={9} fill="#fff7ed" stroke={ATTENTION} />
      <text x={20} y={12.5} textAnchor="middle" fontSize={9.5} fontWeight={700} fill="#9a3412">
        {speedText(mbps)}
      </text>
    </g>
  )
}

/** The green tick on a switch or an access point the owner trusted, at the top right of its disc, as first boot shows it (#175). */
export function TrustedTick({ shape }: { shape: Shape }) {
  const at = shape.round !== undefined ? shape.round * 0.72 : shape.w / 2
  return (
    <g transform={`translate(${at},${-at})`} role="img" aria-label="Trusted">
      <circle r={8} fill="#059669" stroke="white" strokeWidth={1.5} />
      <path d="M-3.5,0 L-1,2.8 L3.8,-2.6" fill="none" stroke="white" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />
    </g>
  )
}
