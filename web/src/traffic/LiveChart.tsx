// The live chart (#386): traffic over time, now at the right and time on a logarithmic scale to the
// left of it (chart.ts). A device, an access group or a port shows what it received as an area, its
// highest speed pale behind it, and what it sent as a line; the whole home shows one way at a time,
// stacked by access group. The speeds now are numbers above it, and what is under the finger, the
// pointer or the keyboard's focus (arrow keys) is in a tip.
//
// The history comes once, and every live reading goes on from it (follower.ts); its right edge runs
// smoothly a little behind the latest (playhead.ts). It is drawn anew on every frame, only while it can
// be seen, and once a second where the device asks for reduced motion.
import { useEffect, useId, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type PointerEvent } from 'react'
import { api } from '../api/client'
import { useWatching } from '../api/watching'
import { useGroups } from '../groups/live'
import { cx } from '../ui/cx'
import { Segmented } from '../ui/Segmented'
import { speedIn, useTrafficUnit } from '../ui/trafficUnit'
import { ago, EDGE, RANGES, type Range } from './chart'
import { Follower } from './follower'
import { frameAt, type Frame, type Setting, type View } from './frame'
import { DOWNLOAD, partsOf, UPLOAD } from './groups'
import { Playhead } from './playhead'
import { keyOf, sourceOf, type Of } from './sources'
import { Key, Tip, within, type TipLine } from './Tip'
import { useOnScreen } from './useOnScreen'
import { useWidth } from './useWidth'

const RANGE_NAMES = Object.keys(RANGES) as Range[]

/** What it received and sent are called: to and from the internet, or in and out of a port. */
export const INTERNET = { received: 'Download', sent: 'Upload' }
export const PORT = { received: 'In', sent: 'Out' }

export function LiveChart({ of, names = INTERNET, ranges = RANGE_NAMES, range: first = 'Year', height = 250 }: { of: Of; names?: typeof INTERNET; ranges?: Range[]; range?: Range; height?: number }) {
  const box = useRef<HTMLDivElement>(null)
  const width = useWidth(box)
  const onScreen = useOnScreen(box)
  const [range, setRange] = useState(first)
  const [way, setWay] = useState(INTERNET.received)
  const unit = useTrafficUnit()
  const groups = useGroups()
  const view = useMemo<View>(() => (of.kind === 'home' ? { by: 'group', way: way === INTERNET.sent ? 'sent' : 'received', parts: partsOf(groups ?? []) } : { by: 'way' }), [of.kind, way, groups])
  const setting = useMemo<Setting>(() => ({ view, range, unit, width, height }), [view, range, unit, width, height])
  // A port's readings come faster while its panel watches its item (infrastructure/watch.ts).
  useWatching(watchTraffic, onScreen && of.kind !== 'port')
  const { frame, failed } = useFrames(of, setting, onScreen)

  const [hover, setHover] = useState<number | null>(null)
  const move = (e: PointerEvent) => setHover(e.clientX - e.currentTarget.getBoundingClientRect().left)
  const step = (e: KeyboardEvent) => {
    const by = { ArrowLeft: -8, ArrowRight: 8 }[e.key]
    if (!by) return
    e.preventDefault()
    setHover((at) => Math.min(Math.max((at ?? width - EDGE.right) + by, EDGE.left), width - EDGE.right))
  }
  const inPlot = frame?.points.filter((p) => p.x >= EDGE.left && p.x <= width - EDGE.right) ?? []
  const point = hover === null || !inPlot.length ? undefined : inPlot.reduce((a, b) => (Math.abs(b.x - hover) < Math.abs(a.x - hover) ? b : a))

  const speed = (bps: number) => speedIn(bps, unit)
  const total = (parts: number[]) => parts.reduce((a, b) => a + b, 0)
  // Nothing was read yet while there is no point: no speed is known, not even that there is none.
  const now = frame?.points.length ? frame.now : undefined
  const label = !frame || !now
    ? 'Traffic'
    : of.kind === 'home'
      ? `${way} now: ${speed(total(now.parts))} ${unit} in all${frame.listed.map(({ part, speed: bps }) => (bps === undefined ? '' : `, ${part.name} ${speed(bps)}`)).join('')}`
      : `Now: ${names.received} ${speed(now.received)} ${unit}, ${names.sent} ${speed(now.sent)} ${unit}`
  const tip = (): TipLine[] => {
    if (!frame || !point) return []
    const said = frame.said(point)
    if (of.kind === 'home')
      return [...frame.parts.map((p, n) => ({ colour: p.colour, value: `${speed(said.parts[n])} ${unit}`, name: p.name })).filter((_, n) => said.parts[n]).reverse(), { value: `${speed(total(said.parts))} ${unit}`, name: 'in all' }]
    return [
      { colour: DOWNLOAD, value: `${speed(said.received)} ${unit}`, name: names.received.toLowerCase() },
      ...(said.highest > said.received * 1.05 ? [{ colour: PALE, value: `${speed(said.highest)} ${unit}`, name: 'highest' }] : []),
      { colour: UPLOAD, value: `${speed(said.sent)} ${unit}`, name: names.sent.toLowerCase() },
    ]
  }

  return (
    <div data-live-chart={frame ? 'drawn' : 'waiting'}>
      {/* Above the names: how many there are depends on them, and a button mustn't move as it is tapped. */}
      {(ranges.length > 1 || of.kind === 'home') && (
        <div className="mb-2 flex flex-wrap justify-between gap-2">
          {ranges.length > 1 && <Segmented small aria-label="How far back" options={ranges} value={range} onChange={setRange} />}
          {of.kind === 'home' && <Segmented small aria-label="Which way" options={[INTERNET.received, INTERNET.sent]} value={way} onChange={setWay} />}
        </div>
      )}
      {/* Each number has room for the longest there is, so nothing beside it moves. */}
      {of.kind === 'home' ? (
        <dl className="grid min-h-8 grid-flow-row-dense grid-cols-2 items-baseline gap-x-4 text-sm sm:flex sm:flex-wrap">
          <Now name="In all" value={now ? speed(total(now.parts)) : '–'} unit={unit} className="col-span-2" room="sm:min-w-[calc(5ch+3rem)]" />
          {frame?.listed.map(({ part, speed: bps }) => (
            <Now key={part.key} name={part.name} value={bps === undefined ? undefined : speed(bps)} colour={part.colour} spread className={part.name.length > SHORT && bps !== undefined ? 'col-span-2' : ''} room="min-w-[5ch] text-right sm:text-left" />
          ))}
        </dl>
      ) : (
        <dl className="flex min-h-8 items-baseline gap-x-2 text-sm sm:gap-x-4">
          <Now name={names.received} value={now ? speed(now.received) : '–'} colour={DOWNLOAD} className={TIGHT} room="min-w-[5ch]" />
          <Now name={names.sent} value={now ? speed(now.sent) : '–'} unit={unit} colour={UPLOAD} line className={TIGHT} />
        </dl>
      )}
      <div
        ref={box}
        tabIndex={0}
        role="img"
        aria-label={label}
        className="relative mt-2 touch-pan-y"
        style={{ height }}
        onPointerMove={move}
        onPointerDown={move}
        onPointerLeave={() => setHover(null)}
        onPointerCancel={() => setHover(null)}
        onKeyDown={step}
        onBlur={() => setHover(null)}
      >
        {frame && <Drawing frame={frame} at={point?.x} />}
        {frame && point && <Tip title={ago(point.age, RANGES[range])} lines={tip()} style={width < 500 ? { bottom: height - EDGE.top + 6, ...within(point.x, width) } : { top: 4, ...(point.x > width / 2 ? { right: width - point.x + 12 } : { left: point.x + 12 }) }} />}
        {failed && !frame && <p className="absolute inset-x-0 top-1/3 text-center text-sm text-slate-500">{failed}</p>}
      </div>
    </div>
  )
}

const watchTraffic = () => api.POST('/api/v1/traffic/watch')

/** The highest speed's pale blue. */
const PALE = '#b3d1f5'

/** Two speeds stay on one line, each in its place, on the narrowest phones too. */
const TIGHT = 'shrink-0 max-[380px]:gap-1 max-[380px]:[&>dd]:text-base'

/** The longest name that shares its line with another on a phone, in letters. */
const SHORT = 9

/** One speed now: its colour, its name and the number, if it has one. `room` keeps some for the number; `spread` puts it at the end of its column on a phone. */
function Now({ name, value, unit, colour, line, spread, className, room }: { name: string; value?: string; unit?: string; colour?: string; line?: boolean; spread?: boolean; className?: string; room?: string }) {
  return (
    <div className={cx('flex min-w-0 items-baseline gap-1.5', className)}>
      {colour && (
        <span className="self-center">
          <Key colour={colour} line={line} />
        </span>
      )}
      <dt className={cx('text-slate-500', spread && 'min-w-0 flex-1 truncate sm:flex-none')}>{name}</dt>
      {value !== undefined && (
        <dd className={cx('text-lg font-semibold whitespace-nowrap text-slate-900 tabular-nums', room)}>
          {value}
          {unit && <span className="text-sm font-normal text-slate-500"> {unit}</span>}
        </dd>
      )}
    </div>
  )
}

/** A frame, drawn; and a line at `at`, where the tip is. */
function Drawing({ frame, at }: { frame: Frame; at?: number }) {
  const clip = useId()
  const { width, height } = frame.setting
  const { paths } = frame
  const [right, bottom] = [width - EDGE.right, height - EDGE.bottom]
  return (
    <svg width={width} height={height} className="block overflow-visible text-[11px]" aria-hidden="true">
      <clipPath id={clip}>
        <rect x={EDGE.left} width={Math.max(right - EDGE.left, 0)} height={height} />
      </clipPath>
      {frame.speeds.map(({ value, y }) => (
        <g key={value}>
          <line x1={EDGE.left} x2={right} y1={y} y2={y} className="stroke-slate-200" />
          <text x={EDGE.left - 6} y={y + 4} textAnchor="end" className="fill-slate-500">
            {value}
          </text>
        </g>
      ))}
      {frame.times.map(({ x, label, labelAt }, n) => (
        <g key={n}>
          <line x1={x} x2={x} y1={EDGE.top} y2={bottom} className="stroke-slate-200" />
          {label && (
            <text x={labelAt} y={height - 6} textAnchor="middle" className="fill-slate-500">
              {label}
            </text>
          )}
        </g>
      ))}
      <g clipPath={`url(#${clip})`} strokeLinejoin="round">
        {paths && (
          <>
            <path d={paths.highest} fill={DOWNLOAD} opacity={0.16} />
            <path d={paths.area} fill={DOWNLOAD} opacity={0.35} />
            <path d={paths.received} fill="none" stroke={DOWNLOAD} strokeWidth={2} />
            <path d={paths.sent} fill="none" stroke={UPLOAD} strokeWidth={2} />
          </>
        )}
        {[...frame.layers].reverse().map(({ part, path }) => (
          <path key={part.key} d={path} fill={part.colour} />
        ))}
        {frame.seams && <path d={frame.seams} fill="none" stroke="white" strokeWidth={0.75} />}
      </g>
      {at !== undefined && <line x1={at} x2={at} y1={EDGE.top} y2={bottom} className="stroke-slate-500" />}
    </svg>
  )
}

/** The chart's frames, one after another while it is on the screen; `undefined` until the history is read, and why it can't be. */
function useFrames(of: Of, setting: Setting, onScreen: boolean): { frame?: Frame; failed?: string } {
  const [drawn, setDrawn] = useState<{ follower: Follower; frame?: Frame; failed?: string }>()
  const still = useReducedMotion()
  const key = keyOf(of)
  // The same follower for as long as it is of the same thing, whichever object says so.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const { follower, playhead } = useMemo(() => ({ follower: new Follower(sourceOf(of)), playhead: new Playhead() }), [key])
  useEffect(() => follower.start(), [follower])
  useEffect(() => {
    if (!onScreen || !setting.width) return
    const draw = () => {
      const { recording, heard, failed } = follower
      if (!recording || !heard) return setDrawn((was) => (was?.follower === follower && was.failed === failed ? was : { follower, failed }))
      const now = playhead.move(performance.now(), heard)
      setDrawn((was) => ({ follower, frame: frameAt(recording, now, setting, still || was?.follower !== follower ? undefined : was.frame) }))
    }
    if (still) {
      draw()
      const every = setInterval(draw, 1000)
      return () => clearInterval(every)
    }
    let next = 0
    const run = () => {
      draw()
      next = requestAnimationFrame(run)
    }
    run()
    return () => cancelAnimationFrame(next)
  }, [follower, playhead, setting, onScreen, still])
  return drawn?.follower === follower ? drawn : {}
}

const REDUCED = '(prefers-reduced-motion: reduce)'

/** Whether the device asks for reduced motion. */
const useReducedMotion = () => useSyncExternalStore(onReducedMotion, () => matchMedia(REDUCED).matches)
const onReducedMotion = (changed: () => void) => {
  const query = matchMedia(REDUCED)
  query.addEventListener('change', changed)
  return () => query.removeEventListener('change', changed)
}
