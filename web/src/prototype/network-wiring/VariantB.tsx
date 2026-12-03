// PROTOTYPE (#140), variant B: one item at a time, drawn large, with only its nearest neighbours:
// what it hangs off above, what hangs off it below, one under the other in port order, each cable
// from its own port to the neighbour's. Tap a neighbour to move to it, the path back to the Internet
// sits on top, and the item itself opens its sheet.
import type { VariantProps } from './NetworkWiringPrototype'
import type { Item } from './data'
import { index } from './data'
import { Edge, InternetSvg, ItemSvg, geom } from './art'

const W = 360
const SCALE = 1.5

export function VariantB({ marks, select, selected, focus, setFocus, root }: VariantProps) {
  const { parent, all } = index(root)
  const item = all.get(focus) ?? root
  const up = parent.get(item.id)
  const path: Item[] = []
  for (let at: Item | undefined = item; at; at = parent.get(at.id)?.item) path.unshift(at)

  const g = geom(item, 'h')
  const fx = (W - g.w * SCALE) / 2
  const fy = 120
  const upAt = { x: fx + g.up.x * SCALE, y: fy + g.up.y * SCALE }
  const n = item.children.length
  const laneTop = fy + g.h * SCALE + 14
  const left = 24 + n * 6

  // Neighbours below, one under the other in port order; each cable drops to a lane of its own, runs
  // left to a gutter of its own, down to the neighbour, and into its uplink: no two cross.
  let y = laneTop + n * 6 + 34
  const cards = item.children.map((a, i) => {
    const cg = geom(a.item, 'h')
    const card = { a, i, x: left + 8, y }
    y += cg.h + (a.item.kind === 'device' ? 22 : 44)
    return card
  })
  const height = y + 90
  const neighbour = (it: Item) => (it.kind === 'device' ? select(it) : setFocus(it.id))

  return (
    <div className="absolute inset-0 flex flex-col">
      <nav className="flex flex-wrap items-center gap-1 px-4 pb-2 text-sm">
        {path.map((p, i) => (
          <span key={p.id} className="flex items-center gap-1">
            {i > 0 && <span className="text-slate-400">›</span>}
            <button type="button" onClick={() => setFocus(p.id)} className={p.id === item.id ? 'font-semibold' : 'text-blue-600'}>
              {p.kind === 'inferred' ? 'Inferred switch' : p.name}
            </button>
          </span>
        ))}
      </nav>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <svg viewBox={`0 0 ${W} ${height}`} className="w-full">
          {up ? (
            (() => {
              const pg = geom(up.item, 'h')
              const px = (W - pg.w) / 2
              const py = 24
              const out = pg.down(up.attach)
              return (
                <>
                  <Edge from={{ x: px + out.x, y: py + out.y }} to={upAt} o="h" a={up.attach} accepted={marks.accepted} />
                  <g opacity={0.75}>
                    <ItemSvg item={up.item} o="h" x={px} y={py} accepted={marks.accepted} onSelect={(it) => setFocus(it.id)} />
                  </g>
                </>
              )
            })()
          ) : (
            <>
              <InternetSvg x={upAt.x - 18} y={30} />
              <path d={`M${upAt.x},66 V${upAt.y}`} stroke="#3b82f6" strokeWidth={2} />
            </>
          )}
          {cards.map(({ a, i, x, y }) => {
            const out = g.down(a)
            const from = { x: fx + out.x * SCALE, y: fy + out.y * SCALE }
            const cg = geom(a.item, 'h')
            const to = { x: x + cg.up.x, y: y + cg.up.y }
            const lane = laneTop + i * 6
            const gutter = 20 + (n - 1 - i) * 6
            const anomaly = a.anomaly && !marks.accepted.has(`link:${a.item.id}`)
            return (
              <path
                key={a.item.id}
                d={`M${from.x},${from.y} V${lane} H${gutter} V${to.y - 12 - (a.item.kind === 'device' ? 0 : 14)} H${to.x} V${to.y}`}
                fill="none"
                stroke={anomaly ? '#f97316' : a.wifi ? '#38bdf8' : '#94a3b8'}
                strokeWidth={2}
                strokeDasharray={a.wifi ? '2 4' : a.unconfirmed ? '6 4' : undefined}
              />
            )
          })}
          <g transform={`translate(${fx},${fy}) scale(${SCALE})`}>
            <ItemSvg item={item} o="h" x={0} y={0} selected={selected?.id === item.id} accepted={marks.accepted} onSelect={select} />
          </g>
          {cards.map(({ a, x, y }) => (
            <ItemSvg key={a.item.id} item={a.item} o="h" x={x} y={y} accepted={marks.accepted} onSelect={neighbour} selected={selected?.id === a.item.id} />
          ))}
        </svg>
      </div>
    </div>
  )
}
