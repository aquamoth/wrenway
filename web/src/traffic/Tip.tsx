// The box that says what is under the finger, the pointer or the keyboard's focus in a chart: a title,
// and a line for each value, its colour before it. It lies over the chart and takes no taps.
import type { CSSProperties } from 'react'
import { cx } from '../ui/cx'

export type TipLine = { colour?: string; value: string; name: string }

export function Tip({ title, lines, style }: { title: string; lines: TipLine[]; style: CSSProperties }) {
  return (
    <div aria-hidden="true" style={style} className="pointer-events-none absolute z-10 rounded-lg border border-slate-200 bg-white px-2.5 py-2 text-xs whitespace-nowrap shadow-md">
      <p className="font-semibold">{title}</p>
      {lines.map((l, n) => (
        <p key={n} className="flex items-center gap-1.5">
          {l.colour && <Key colour={l.colour} />}
          <b className="font-semibold tabular-nums">{l.value}</b>
          <span className="text-slate-500">{l.name}</span>
        </p>
      ))}
    </div>
  )
}

/** Where a tip about something at `x` goes, in a drawing `width` wide, so all of it is inside: right over it in the middle, and to its side the nearer it is to an edge. */
export const within = (x: number, width: number) => ({ left: x, transform: `translateX(-${width ? Math.round((x / width) * 100) : 0}%)` })

/** A colour, as it is in the chart: a box, or a line for what the chart draws as one. */
export function Key({ colour, line = false }: { colour: string; line?: boolean }) {
  return <span aria-hidden="true" className={cx('inline-block w-2.5 shrink-0', line ? 'h-0.5' : 'h-2.5 rounded-[3px]')} style={{ background: colour }} />
}
