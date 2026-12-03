// PROTOTYPE (#140), variant C: only the infrastructure, top-down and fitted to the screen's width:
// the Internet, the router with its WAN on top and its LAN ports below, each switch a front panel of
// its ports. Every device is a dot in its access group's colour under the port it is on (hollow while
// offline), or under the access point or inferred switch it is behind. Tap a dot for the device.
import type { VariantProps } from './NetworkWiringPrototype'
import type { Attach, Item } from './data'
import { GROUPS } from './data'
import { Edge, InternetSvg, ItemSvg, geom, type Point } from './art'

const GAP = 22
const DOT = 7
const ROW = 46 // under an item: room for its dots

const isInfra = (a: Attach) => a.item.kind !== 'device'

function width(item: Item): number {
  const g = geom(item, 'h')
  const kids = item.children.filter(isInfra)
  const own = Math.max(g.w, item.kind === 'ap' || item.kind === 'inferred' ? item.children.length * 18 : 0)
  if (!kids.length) return own
  return Math.max(own, kids.reduce((n, a) => n + width(a.item), 0) + GAP * (kids.length - 1))
}

type Placed = { item: Item; x: number; y: number }
type Wire = { from: Point; to: Point; a: Attach; lane: number }
type Dot = { item: Item; x: number; y: number }

function layout(root: Item) {
  const nodes: Placed[] = []
  const wires: Wire[] = []
  const dots: Dot[] = []
  const place = (item: Item, left: number, y: number) => {
    const g = geom(item, 'h')
    const span = width(item)
    const x = left + (span - g.w) / 2
    nodes.push({ item, x, y })
    // Devices as dots: under their port on a panel, in a row under an access point or inferred switch.
    const devices = item.children.filter((a) => !isInfra(a))
    if (item.kind === 'router' || item.kind === 'switch') {
      const stacked = new Map<number, number>()
      for (const a of devices) {
        const out = g.down(a)
        const n = stacked.get(out.x) ?? 0
        stacked.set(out.x, n + 1)
        dots.push({ item: a.item, x: x + out.x, y: y + g.h + 14 + n * 16 })
      }
    } else {
      devices.forEach((a, i) => dots.push({ item: a.item, x: x + g.w / 2 + (i - (devices.length - 1) / 2) * 18, y: y + g.h + 18 }))
    }
    const kids = item.children.filter(isInfra)
    let cursor = left + (span - (kids.reduce((n, a) => n + width(a.item), 0) + GAP * (kids.length - 1))) / 2
    const cy = y + g.h + ROW + 20
    kids.forEach((a, i) => {
      const cw = width(a.item)
      const cg = geom(a.item, 'h')
      const childX = cursor + (cw - cg.w) / 2
      const out = g.down(a)
      wires.push({ from: { x: x + out.x, y: y + out.y }, to: { x: childX + cg.up.x, y: cy + cg.up.y }, a, lane: y + g.h + ROW - 8 + i * 5 })
      place(a.item, cursor, cy)
      cursor += cw + GAP
    })
  }
  const total = width(root)
  place(root, 16, 104)
  let h = 0
  for (const n of nodes) h = Math.max(h, n.y + geom(n.item, 'h').h + ROW + 30)
  return { nodes, wires, dots, w: total + 32, h }
}

export function VariantC({ marks, select, selected, root }: VariantProps) {
  const { nodes, wires, dots, w, h } = layout(root)
  const router = nodes[0]
  const wan = { x: router.x + geom(root, 'h').up.x, y: router.y }
  return (
    <div className="absolute inset-0 overflow-y-auto px-2">
      <svg viewBox={`0 0 ${w} ${h}`} className="w-full">
        <InternetSvg x={wan.x - 18} y={26} />
        <path d={`M${wan.x},62 V${wan.y}`} stroke="#3b82f6" strokeWidth={2} />
        {wires.map((wire) => {
          const anomaly = wire.a.anomaly && !marks.accepted.has(`link:${wire.a.item.id}`)
          return (
            <path
              key={wire.a.item.id}
              d={`M${wire.from.x},${wire.from.y} V${wire.lane} H${wire.to.x} V${wire.to.y}`}
              fill="none"
              stroke={anomaly ? '#f97316' : wire.a.wifi ? '#38bdf8' : '#94a3b8'}
              strokeWidth={2}
              strokeDasharray={wire.a.unconfirmed ? '6 4' : undefined}
            />
          )
        })}
        {nodes.map(({ item, x, y }) => (
          <ItemSvg key={item.id} item={item} o="h" x={x} y={y} selected={selected?.id === item.id} accepted={marks.accepted} onSelect={select} />
        ))}
        {dots.map(({ item, x, y }) => {
          const color = GROUPS[item.group ?? 'untrusted'].color
          return (
            <g key={item.id} onClick={() => select(item)} style={{ cursor: 'pointer' }}>
              <circle cx={x} cy={y} r={DOT + 6} fill="transparent" />
              <circle cx={x} cy={y} r={DOT} fill={item.online === false ? 'white' : color} stroke={color} strokeWidth={2} />
              {selected?.id === item.id && <circle cx={x} cy={y} r={DOT + 4} fill="none" stroke="#2563eb" strokeWidth={2} />}
            </g>
          )
        })}
      </svg>
    </div>
  )
}
