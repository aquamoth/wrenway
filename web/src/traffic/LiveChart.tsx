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
  const now = frame?.now
  const label = !now
    ? 'Traffic'
    : of.kind === 'home'
      ? `${way} now: ${speed(total(now.parts))} ${unit} in all${frame.parts.map((p, n) => `, ${p.name} ${speed(now.parts[n])}`).join('')}`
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
    <div data-live-chart={frame ? 'drawn' : undefined}>
      {/* Each number has room for the longest there is, so nothing beside them moves. */}
      <dl className="flex min-h-8 flex-wrap items-baseline gap-x-4 text-sm">
        {of.kind === 'home' ? (
          <>
            <Now name="In all" value={now && speed(total(now.parts))} unit={unit} />
            {frame?.parts.map((p, n) => <Now key={p.key} name={p.name} value={speed(frame.now.parts[n])} colour={p.colour} />)}
          </>
        ) : (
          <>
            <Now name={names.received} value={now && speed(now.received)} colour={DOWNLOAD} />
            <Now name={names.sent} value={now && speed(now.sent)} unit={unit} colour={UPLOAD} line />
          </>
        )}
      </dl>
      {(ranges.length > 1 || of.kind === 'home') && (
        <div className="mt-2 flex flex-wrap justify-between gap-2">
          {ranges.length > 1 && <Segmented small aria-label="How far back" options={ranges} value={range} onChange={setRange} />}
          {of.kind === 'home' && <Segmented small aria-label="Which way" options={[INTERNET.received, INTERNET.sent]} value={way} onChange={setWay} />}
        </div>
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
        {frame && point && <Tip title={ago(point.age)} lines={tip()} style={{ top: 4, ...(width < 500 ? within(point.x, width) : point.x > width / 2 ? { right: width - point.x + 12 } : { left: point.x + 12 }) }} />}
        {failed && !frame && <p className="absolute inset-x-0 top-1/3 text-center text-sm text-slate-500">{failed}</p>}
      </div>
    </div>
  )
}

const watchTraffic = () => api.POST('/api/v1/traffic/watch')

/** The highest speed's pale blue. */
const PALE = '#b3d1f5'

/** One speed now: its colour, its name and the number. */
function Now({ name, value, unit, colour, line }: { name: string; value?: string; unit?: string; colour?: string; line?: boolean }) {
  return (
    <div className="flex items-baseline gap-1.5">
      {colour && (
        <span className="self-center">
          <Key colour={colour} line={line} />
        </span>
      )}
      <dt className="text-slate-500">{name}</dt>
      <dd className={cx('text-lg font-semibold whitespace-nowrap text-slate-900 tabular-nums', unit ? 'min-w-[calc(5ch+3rem)]' : 'min-w-[5ch]')}>
        {value ?? '–'}
        {unit && <span className="text-sm font-normal text-slate-500"> {unit}</span>}
      </dd>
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
        {frame.layers.map(({ part, path }) => (
          <path key={part.key} d={path} fill={part.colour} stroke="white" strokeWidth={0.6} />
        ))}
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
