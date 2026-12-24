// A usual week (#387): each hour of each day of the week, the darker the more is used, with a usual
// day's hours above it and each whole day at its side. The appliance works it out.
import { Fragment, useRef } from 'react'
import { bytesText, two, WEEKDAYS } from './format'
import { Tip, within } from './Tip'
import { capped } from './UsageBars'
import { cellName, type Week } from './usage'
import { useCells } from './useCells'
import { useWidth } from './useWidth'

const [LEFT, TOP, ROW] = [34, 46, 20]
const HEIGHT = TOP + 7 * ROW + 20

export function UsualWeek({ week, colour, name }: { week: Week; colour: string; name: string }) {
  const box = useRef<HTMLDivElement>(null)
  const svg = useRef<SVGSVGElement>(null)
  const width = useWidth(box)
  const narrow = width < 500
  const right = narrow ? 54 : 100
  const slot = Math.max(width - LEFT - right, 0) / 24
  const there = ({ row, column }: { row: number; column: number }) => row >= 0 && row <= 7 && column >= 0 && column <= (row ? 24 : 23)
  const { on, drawing, cell } = useCells(
    svg,
    (x, y) => {
      const at = { row: y < TOP - 3 ? 0 : Math.floor((y - TOP) / ROW) + 1, column: Math.min(Math.floor((x - LEFT) / slot), 24) }
      return there(at) ? at : null
    },
    there,
    { row: 0, column: 0 },
  )
  const bytesAt = (row: number, column: number) => (row === 0 ? week.byHour[column] : column === 24 ? week.byDay[row - 1] : week.hours[row - 1][column]) ?? null
  const said = (row: number, column: number) => {
    const bytes = bytesAt(row, column)
    return bytes === null ? 'Not counted yet' : bytesText(bytes)
  }
  const most = (all: (number | null)[]) => Math.max(1, ...all.map((v) => v ?? 0))
  const [mostHour, mostUsual, mostDay] = [most(week.hours.flat()), most(week.byHour), most(week.byDay)]
  const lit = (row: number, column: number) => (on?.row === row && on.column === column ? 'fill-slate-900/10 stroke-slate-500' : 'fill-transparent')
  const middle = on && (on.column === 24 ? width - right / 2 : LEFT + slot * (on.column + 0.5))

  return (
    <div ref={box} className="relative" style={{ height: HEIGHT }}>
      <svg ref={svg} width={width} height={HEIGHT} role="group" aria-label={week.title} className="block touch-pan-y overflow-visible text-[11px]" {...drawing}>
        <g aria-hidden="true">
          {week.byHour.map((bytes, hour) => {
            const height = ((bytes ?? 0) / mostUsual) * (TOP - 8)
            return (
              <Fragment key={hour}>
                <path d={capped(LEFT + slot * hour + 1, TOP - 4 - height, Math.max(slot - 2, 1), height, 2)} fill={colour} fillOpacity={0.55} />
                {hour % (narrow ? 6 : 3) === 0 && (
                  <text x={LEFT + slot * (hour + 0.5)} y={HEIGHT - 5} textAnchor="middle" className="fill-slate-500">
                    {two(hour)}
                  </text>
                )}
              </Fragment>
            )
          })}
          {week.hours.map((hours, day) => (
            <Fragment key={day}>
              <text x={0} y={TOP + ROW * day + 14} className="fill-slate-500">
                {WEEKDAYS[day].slice(0, 3)}
              </text>
              {hours.map((bytes, hour) => (
                <rect key={hour} x={LEFT + slot * hour + 1} y={TOP + ROW * day + 1} width={Math.max(slot - 2, 1)} height={ROW - 2} rx={2} fill={colour} fillOpacity={bytes === null ? 0.02 : 0.05 + (0.85 * bytes) / mostHour} />
              ))}
              {!narrow && <rect x={width - right + 8} y={TOP + ROW * day + 4} width={Math.max(((week.byDay[day] ?? 0) / mostDay) * (right - 58), 1)} height={ROW - 8} rx={2} fill={colour} fillOpacity={0.55} />}
              <text x={width} y={TOP + ROW * day + 14} textAnchor="end" className="fill-slate-500 tabular-nums">
                {week.byDay[day] === null ? '–' : bytesText(week.byDay[day])}
              </text>
            </Fragment>
          ))}
        </g>
        {Array.from({ length: 8 }, (_, row) =>
          Array.from({ length: row ? 25 : 24 }, (_, column) => (
            <rect
              key={`${row}:${column}`}
              {...cell({ row, column })}
              role="img"
              aria-label={`${cellName(row, column)}: ${said(row, column)}`}
              x={column === 24 ? width - right + 4 : LEFT + slot * column}
              y={row ? TOP + ROW * (row - 1) : 0}
              width={column === 24 ? right - 4 : slot}
              height={row ? ROW : TOP - 3}
              rx={2}
              className={`outline-none ${lit(row, column)}`}
            />
          )),
        )}
      </svg>
      {on && middle !== null && (
        <Tip title={cellName(on.row, on.column)} lines={[{ colour, value: said(on.row, on.column), name }]} style={{ bottom: HEIGHT - (on.row ? TOP + ROW * (on.row - 1) : 0) + 6, ...within(middle, width) }} />
      )}
    </div>
  )
}
