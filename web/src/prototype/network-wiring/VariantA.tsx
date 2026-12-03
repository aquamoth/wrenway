// PROTOTYPE (#140), variant A: the whole scheme left to right. The Internet, the router with its WAN
// on the left and its LAN ports on the right, each switch a column of its ports, devices last. Pan by
// scrolling; + and − zoom; ⊖/+N folds an item's children away.
import { useState } from 'react'
import type { VariantProps } from './NetworkWiringPrototype'
import type { Attach, Item } from './data'
import { deviceCount } from './data'
import { Edge, InternetSvg, ItemSvg, geom, type Point } from './art'

type Placed = { item: Item; x: number; y: number }
type Wire = { from: Point; to: Point; a: Attach; mid: number }

function layout(root: Item, folded: Set<string>) {
  const nodes: Placed[] = []
  const wires: Wire[] = []
  const place = (item: Item, x: number, y: number): number => {
    const g = geom(item, 'v')
    nodes.push({ item, x, y })
    if (folded.has(item.id)) return g.h + 20
    let cursor = y
    let bottom = y + g.h + (item.children.length ? 20 : 0)
    item.children.forEach((a, i) => {
      const cg = geom(a.item, 'v')
      const out = g.down(a)
      const cx = x + g.w + (a.item.kind === 'device' ? 46 : 70)
      const cy = Math.max(cursor, y + out.y - cg.up.y)
      const h = place(a.item, cx, cy)
      wires.push({ from: { x: x + out.x, y: y + out.y }, to: { x: cx + cg.up.x, y: cy + cg.up.y }, a, mid: x + g.w + 10 + i * 7 })
      cursor = cy + Math.max(h, cg.h) + (a.item.kind === 'device' ? 8 : 30)
      bottom = Math.max(bottom, cursor)
    })
    return bottom - y
  }
  const h = place(root, 110, 30)
  let w = 0
  for (const n of nodes) w = Math.max(w, n.x + geom(n.item, 'v').w + 30)
  return { nodes, wires, w, h: h + 60 }
}

export function VariantA({ root, marks, select, selected }: VariantProps) {
  const [folded, setFolded] = useState(new Set<string>())
  const [zoom, setZoom] = useState(0.8)
  const { nodes, wires, w, h } = layout(root, folded)
  const toggle = (id: string) => {
    const next = new Set(folded)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    setFolded(next)
  }
  const router = geom(root, 'v')
  const wan = { x: 110 + router.up.x, y: 30 + router.up.y }
  return (
    <div className="absolute inset-0">
      <div className="h-full overflow-auto">
        <svg width={w * zoom} height={h * zoom} viewBox={`0 0 ${w} ${h}`}>
          <InternetSvg x={12} y={wan.y - 18} />
          <path d={`M48,${wan.y} H${wan.x}`} stroke="#3b82f6" strokeWidth={2} />
          {wires.map((wire) => (
            <Edge key={wire.a.item.id} from={wire.from} to={wire.to} o="v" a={wire.a} accepted={marks.accepted} mid={wire.mid} />
          ))}
          {nodes.map(({ item, x, y }) => (
            <ItemSvg
              key={item.id}
              item={item}
              o="v"
              x={x}
              y={y}
              selected={selected?.id === item.id}
              accepted={marks.accepted}
              onSelect={select}
              collapsed={folded.has(item.id) ? deviceCount(item) || item.children.length : undefined}
              onToggle={item.children.length && item.kind !== 'router' ? () => toggle(item.id) : undefined}
            />
          ))}
        </svg>
      </div>
      <div className="absolute bottom-24 left-3 flex flex-col gap-2">
        {[
          ['+', () => setZoom(Math.min(2, zoom * 1.25))],
          ['−', () => setZoom(Math.max(0.3, zoom / 1.25))],
        ].map(([label, onClick]) => (
          <button key={label as string} type="button" onClick={onClick as () => void} className="size-10 rounded-full bg-white text-xl shadow">
            {label as string}
          </button>
        ))}
      </div>
    </div>
  )
}
