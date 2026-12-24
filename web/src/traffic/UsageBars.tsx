// The bars of a day, a month or a year (#387): each hour, day or month, its access groups on top of one
// another. A tap on a day or a month opens it as a period of its own.
import { useRef } from 'react'
import { ALL, type Part } from './groups'
import { bytesText } from './format'
import { Tip, within } from './Tip'
import { labelled, roundUp, type Bar, type Period } from './usage'
import { useCells } from './useCells'
import { useWidth } from './useWidth'

const HEIGHT = 210
const [LEFT, TOP, BOTTOM] = [48, 10, 22]
const PLOT = HEIGHT - TOP - BOTTOM

export function UsageBars({ period, bars, parts, label, onOpen }: { period: Period; bars: Bar[]; parts: Part[]; label: string; onOpen: (day: string) => void }) {
  const box = useRef<HTMLDivElement>(null)
  const svg = useRef<SVGSVGElement>(null)
  const width = useWidth(box)
  const slot = Math.max(width - LEFT, 0) / Math.max(bars.length, 1)
  const started = (n: number) => n >= 0 && n < bars.length && bars[n].parts.length > 0
  const { on, clear, drawing, cell } = useCells(
    svg,
    (x) => {
      const n = Math.floor((x - LEFT) / slot)
      return started(n) ? { row: 0, column: n } : null
    },
    ({ row, column }) => row === 0 && started(column),
    { row: 0, column: 0 },
  )
  const total = (bar: Bar) => bar.parts.reduce((a, b) => a + b, 0)
  const most = Math.max(0, ...bars.map(total))
  const top = roundUp(most || 1e9)
  const y = (bytes: number) => TOP + PLOT * (1 - bytes / top)
  const thick = Math.min(24, Math.max(3, slot - (slot < 12 ? 2 : 4)))
  const narrow = width < 500
  const shown = on && bars[on.column]
  const lines = shown ? parts.map((p, n) => ({ colour: p.colour, value: bytesText(shown.parts[n]), name: p.name })).filter((_, n) => parts.length === 1 || shown.parts[n]) : []

  return (
    <div ref={box} className="relative" style={{ height: HEIGHT }}>
      <svg ref={svg} width={width} height={HEIGHT} role="group" aria-label={label} className="block touch-pan-y overflow-visible text-[11px]" {...drawing}>
        {[0, 0.5, 1].map((part) => (
          <g key={part} aria-hidden="true">
            <line x1={LEFT} x2={width} y1={y(part * top)} y2={y(part * top)} className="stroke-slate-200" />
            {(most > 0 || part === 0) && (
              <text x={LEFT - 6} y={y(part * top) + 4} textAnchor="end" className="fill-slate-500">
                {bytesText(part * top)}
              </text>
            )}
          </g>
        ))}
        {bars.map((bar, n) => (
          <g key={n} aria-hidden="true">
            <Stack x={LEFT + slot * n + (slot - thick) / 2} width={thick} heights={bar.parts.map((b) => (b / top) * PLOT)} colours={parts.map((p) => p.colour)} />
            {labelled(period, n, narrow) && (
              <text x={LEFT + slot * (n + 0.5)} y={HEIGHT - 5} textAnchor="middle" className="fill-slate-500">
                {narrow && period === 'year' ? bar.label[0] : bar.label}
              </text>
            )}
          </g>
        ))}
        {bars.map(
          ({ name, opens }, n) =>
            started(n) && (
              <rect
                key={n}
                {...cell({ row: 0, column: n })}
                role={opens ? 'button' : 'img'}
                aria-label={`${name}: ${bytesText(total(bars[n]))}`}
                x={LEFT + slot * n}
                y={TOP}
                width={Math.max(slot, 0)}
                height={PLOT}
                rx={4}
                onClick={opens ? () => (clear(), onOpen(opens)) : undefined}
                onKeyDown={(e) => {
                  if (!opens || (e.key !== 'Enter' && e.key !== ' ')) return
                  e.preventDefault()
                  clear()
                  onOpen(opens)
                }}
                className={`outline-none ${opens ? 'cursor-pointer' : ''} ${on?.column === n ? 'fill-slate-900/7' : 'fill-transparent'}`}
              />
            ),
        )}
      </svg>
      {on && shown && (
        <Tip
          title={shown.name}
          lines={parts.length === 1 ? lines : [...lines.reverse(), { value: bytesText(total(shown)), name: 'in all' }]}
          style={{ bottom: HEIGHT - TOP + 6, ...within(LEFT + slot * (on.column + 0.5), width) }}
        />
      )}
    </div>
  )
}

/** One bar: its parts on top of one another, a little apart, the uppermost rounded. */
function Stack({ x, width, heights, colours }: { x: number; width: number; heights: number[]; colours: string[] }) {
  const seen = heights.map((height, n) => ({ height, colour: colours[n] ?? ALL })).filter((p) => p.height >= 0.5)
  let under = TOP + PLOT
  return seen.map(({ height, colour }, n) => {
    const gap = n && height > 4 ? 1.5 : 0
    const bottom = under - gap
    under -= height
    return <path key={n} d={capped(x, under, width, bottom - under, n === seen.length - 1 ? 4 : 0)} fill={colour} />
  })
}

/** A box whose upper corners are rounded by `round`, as an SVG path. */
export function capped(x: number, y: number, width: number, height: number, round: number): string {
  const r = Math.max(Math.min(round, height, width / 2), 0)
  return `M${x} ${y + height}V${y + r}Q${x} ${y} ${x + r} ${y}H${x + width - r}Q${x + width} ${y} ${x + width} ${y + r}V${y + height}Z`
}
