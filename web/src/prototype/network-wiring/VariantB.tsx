// PROTOTYPE (#140), variant B (the owner's pick): one item at a time, drawn large, with its nearest
// neighbours: what it hangs off above, what hangs off it below, one under the other in port order,
// each cable from its own port to the neighbour's. A neighbour with children of its own folds them
// away with + and −, as on variant A, and unfolds them in place, one level further in. A Wi-Fi
// device's cable carries its signal. Tap a neighbour to move to it; the path back to the router sits
// on top; the item itself opens its sheet.
import { useState } from 'react'
import type { VariantProps } from './NetworkWiringPrototype'
import type { Attach, Item } from './data'
import { index } from './data'
import { Edge, InternetSvg, ItemSvg, SignalBadge, SpeedBadge, cableWidth, geom, type Point } from './art'

const W = 360
const SCALE = 1.5
const DEVICE_PITCH = 92

type Card = { a: Attach; x: number; y: number }
type Cable = { d: string; a: Attach; badge?: Point }

export function VariantB({ marks, select, selected, focus, setFocus, root }: VariantProps) {
  const [open, setOpen] = useState(new Set<string>())
  const { parent, all } = index(root)
  const item = all.get(focus) ?? root
  const up = parent.get(item.id)
  const path: Item[] = []
  for (let at: Item | undefined = item; at; at = parent.get(at.id)?.item) path.unshift(at)

  const g = geom(item, 'h')
  const fx = (W - g.w * SCALE) / 2
  const fy = 120
  const upAt = { x: fx + g.up.x * SCALE, y: fy + g.up.y * SCALE }

  // Each parent's children go one under the other: every cable drops from its port to a lane of its
  // own under the parent, runs left to a gutter of its own, down to its child and into its uplink, so
  // no two cross. An unfolded neighbour's children sit right of its own gutter, one level in.
  const cards: Card[] = []
  const cables: Cable[] = []
  let y = 0
  const lay = (kids: Attach[], port: (a: Attach) => Point, bottom: number, gutterBase: number) => {
    const n = kids.length
    const laneTop = bottom + 12
    const left = gutterBase + n * 6 + 8
    y = laneTop + n * 6 + 34
    // Devices sit in rows, as many as fit; within a row they go right to left in port order, each
    // elbow lower than the one before, so their cables don't cross either.
    const perRow = Math.max(1, Math.floor((W - left - 4) / DEVICE_PITCH))
    let i = 0
    while (i < n) {
      const a = kids[i]
      if (a.item.kind === 'device') {
        let m = 0
        while (m < perRow && i + m < n && kids[i + m].item.kind === 'device') m++
        y += (m - 1) * 7
        for (let k = 0; k < m; k++) cable(kids[i + k], i + k, left + (m - 1 - k) * DEVICE_PITCH, y, (m - 1 - k) * 7)
        y += geom(a.item, 'h').h + 26
        i += m
        continue
      }
      const card = cable(a, i, left, y, 14)
      y += geom(a.item, 'h').h + 44
      if (open.has(a.item.id) && a.item.children.length) {
        const sub = geom(a.item, 'h')
        lay(a.item.children, (c) => ({ x: left + sub.down(c).x, y: card.y + sub.down(c).y }), card.y + sub.h, left + 6)
        y += 10
      }
      i++
    }
    function cable(a: Attach, i: number, x: number, top: number, rise: number) {
      const cg = geom(a.item, 'h')
      const card = { a, x, y: top }
      cards.push(card)
      const from = port(a)
      const to = { x: x + cg.up.x, y: top + cg.up.y }
      const lane = laneTop + i * 6
      const gutter = gutterBase + (n - 1 - i) * 6
      const elbow = to.y - 12 - rise
      const badge = a.signal !== undefined || (a.expected ?? 0) > (a.speed ?? 0) ? (a.item.kind === 'device' ? { x: to.x, y: to.y - 1 } : { x: (gutter + to.x) / 2 + 4, y: elbow }) : undefined
      cables.push({ a, d: `M${from.x},${from.y} V${lane} H${gutter} V${elbow} H${to.x} V${to.y}`, badge })
      return card
    }
  }
  lay(item.children, (a) => ({ x: fx + g.down(a).x * SCALE, y: fy + g.down(a).y * SCALE }), fy + g.h * SCALE, 20)
  const height = y + 90

  const toggle = (id: string) => {
    const next = new Set(open)
    if (next.has(id)) next.delete(id)
    else next.add(id)
    setOpen(next)
  }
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
                  {up.attach.signal !== undefined && <SignalBadge x={upAt.x} y={(py + pg.h + upAt.y) / 2} dbm={up.attach.signal} />}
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
          {cables.map(({ a, d }) => {
            const anomaly = a.anomaly && !marks.accepted.has(`link:${a.item.id}`)
            return <path key={a.item.id} d={d} fill="none" stroke={anomaly ? '#f97316' : a.wifi ? '#38bdf8' : '#94a3b8'} strokeWidth={cableWidth(a)} strokeDasharray={a.wifi ? '2 4' : a.unconfirmed ? '6 4' : undefined} />
          })}
          <g transform={`translate(${fx},${fy}) scale(${SCALE})`}>
            <ItemSvg item={item} o="h" x={0} y={0} selected={selected?.id === item.id} accepted={marks.accepted} onSelect={select} />
          </g>
          {cards.map(({ a, x, y }) => (
            <ItemSvg
              key={a.item.id}
              item={a.item}
              o="h"
              x={x}
              y={y}
              accepted={marks.accepted}
              onSelect={neighbour}
              selected={selected?.id === a.item.id}
              collapsed={open.has(a.item.id) ? undefined : a.item.children.length}
              onToggle={a.item.children.length ? () => toggle(a.item.id) : undefined}
            />
          ))}
          {cables.map(({ a, badge }) => badge && (a.signal !== undefined ? <SignalBadge key={`s-${a.item.id}`} x={badge.x} y={badge.y} dbm={a.signal} /> : <SpeedBadge key={`s-${a.item.id}`} x={badge.x} y={badge.y} a={a} />))}
        </svg>
      </div>
    </div>
  )
}
