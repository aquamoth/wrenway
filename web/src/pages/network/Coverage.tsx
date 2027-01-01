// The Wi-Fi's coverage on the floor plans (#421): a heatmap over the network map, of the best signal at
// each place or of one access point, on one band (coverage.ts), from deep green to deep red over the whole
// plan. Each place that was measured is a dot in its own signal's colour; the rest is a guess from them.
// A tap on an access point shows its heatmap, and on a dot everything measured there. It is of one level of the
// home at a time (#519), and the guess goes by what was measured on them all.
//
// While someone measures with the phone the page is open on (`measuring`, useMeasuring.ts), the card says
// what to do now, and a tap is where they stand: MeasuringScreen.tsx fills the screen until that place is
// done. The card is green then, with what was measured there, and the next tap is the next place. Every place measured has its colour then, whichever access point or band was looked at before, so
// that it shows where they have been.
//
// A browser that can follow the phone (#523, useFollowing.ts) offers to: two taps tell where the phone is, and
// then a blue dot goes along, and places are measured on the way. What to do is said by the dot too while
// something is asked, as that is where whoever walks looks.
//
// A dot is filled where the phone heard the access point, a ring where only the access point heard the
// phone, and a grey one where the access point wasn't measured, which is no weak signal.
import { useCallback, useMemo, useState, useSyncExternalStore, type ReactNode } from 'react'
import { api } from '../../api/client'
import { useLive } from '../../api/live'
import { write } from '../../api/write'
import { dbmText } from '../../devices/signal'
import { BottomSheet } from '../../ui/BottomSheet'
import { ConfirmDialog } from '../../ui/ConfirmDialog'
import { cx } from '../../ui/cx'
import { Segmented } from '../../ui/Segmented'
import { useOpenSheet, type SheetProps } from '../../ui/sheets'
import { bandsOf, colourOf, heatOf, knownOf, listed, RAMP, rowsOf, says, saysWalking, signalAt, signalOnAny, unmeasured, type Band, type Heat, type Measurement, type Row, type Signal } from './coverage'
import type { Pt } from './layout'
import { MeasuringScreen } from './MeasuringScreen'
import { NetworkMap, type NetworkMapProps } from './NetworkMap'
import { laid, planAt, toMap, type FloorPlans, type Laid } from './plans'
import { apartIn, keyOf } from './tree'
import { useFollowing, type Following } from './useFollowing'
import { useMeasuring } from './useMeasuring'

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })
/** What the map keeps free at the bottom as it opens, for the card at its highest: with a full list of signals. */
const CARD = 260
const INK = '#1e293b'
/** The room what is said by the dot takes above it. */
const BUBBLE = 120

type AccessPoint = { id: string; name: string; measurable: boolean }

export function Coverage({ floorPlans, level, measuring: isMeasuring, ...map }: Pick<NetworkMapProps, 'root' | 'reach' | 'internet' | 'mark'> & { floorPlans: FloorPlans; level: number; measuring: boolean }) {
  const openSheet = useOpenSheet()
  const accessPoints = useAccessPoints(floorPlans)
  const wifi = useLive('wifi')?.[0]?.spec.name ?? 'your Wi-Fi'
  const [accessPoint, setAccessPoint] = useState<string>()
  const [wanted, setBand] = useState<Band>('5')
  const all = useMemo(() => laid(floorPlans), [floorPlans])
  const { can, following, start } = useFollowing(isMeasuring)
  const here = useCallback(() => following && placeOf(following, all), [following, all])
  const { spot, measuring, refused, stand } = useMeasuring(isMeasuring, following && here)
  const walking = useWalking(following, here, !!measuring?.on)
  const done = isMeasuring && !!spot && !!measuring?.place?.done && !measuring.trouble && !refused
  const [startingOver, setStartingOver] = useState(false)

  const plans = useMemo(() => all.filter((p) => p.level === level), [all, level])
  // One forgotten since counts no more.
  const measurements = useMemo(
    () => floorPlans.status.measurements.map((m) => ({ ...m, signals: m.signals.filter((s) => accessPoints.some((a) => a.id === s.access_point)) })),
    [floorPlans, accessPoints],
  )
  const bands = bandsOf(measurements)
  const band = bands.includes(wanted) ? wanted : bands[0]
  const chosen = !isMeasuring && accessPoints.some((a) => a.id === accessPoint) ? accessPoint : undefined
  const shown = useMemo(() => ({ accessPoint: chosen, band }), [chosen, band])
  const heat = useMemo(() => {
    const known = knownOf(all, measurements, shown, floorPlans.spec)
    return new Map(
      plans.flatMap((plan): [string, Heat][] => {
        const made = heatOf(plan, known)
        return made ? [[plan.id, made]] : []
      }),
    )
  }, [all, plans, measurements, shown, floorPlans])

  const onTap = (at: Pt) => {
    if (following) return planAt(plans, at) && following.tap(at, level)
    // Not before the phone is found: there is nobody to ask until then.
    if (refused || measuring?.trouble || !measuring?.on) return
    const on = planAt(plans, at)
    if (on) stand({ plan: on.id, ...on.part })
  }
  const nameOf = (id: string) => accessPoints.find((a) => a.id === id)?.name ?? id
  const dots = measurements.flatMap((m) => {
    const plan = plans.find((p) => p.id === m.spot.plan)
    return plan ? [{ measurement: m, at: toMap(plan, m.spot), signal: isMeasuring ? signalOnAny(m, band) : signalAt(m, shown) }] : []
  })

  const missing = unmeasured(measurements, floorPlans.spec, accessPoints)

  return (
    <>
      <NetworkMap
        {...map}
        flat
        floorPlans={floorPlans}
        level={level}
        onOpen={() => {}}
        cover={{
          heat,
          chosen: chosen && keyOf('item', chosen),
          foot: CARD,
          onHub: (node) => accessPoints.some((a) => a.id === node.id) && setAccessPoint(node.id === chosen ? undefined : node.id),
          onTap: isMeasuring ? onTap : undefined,
          over: (screen) => (
            <>
              <svg className="pointer-events-none absolute inset-0 size-full">
                <g role="list" aria-label="Measured places">
                  {dots.map(({ measurement, at, signal }, i) => (
                    <Dot
                      key={measurement.id}
                      at={screen(at)}
                      label={`Place ${i + 1}: ${signal ? `${dbmText(signal.signal_dbm)}${signal.heard_by === 'access_point' ? ', heard by the access point' : ''}` : 'not measured'}`}
                      signal={signal}
                      onOpen={isMeasuring ? undefined : () => openSheet((sheet) => <PlaceSheet id={measurement.id} {...sheet} />)}
                    />
                  ))}
                </g>
              </svg>
              {following && <You following={following} level={level} screen={screen} says={walking} />}
            </>
          ),
        }}
      />
      <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center px-3">
        <section aria-label="Coverage" className={cx('pointer-events-auto flex w-full max-w-md flex-col gap-3 rounded-2xl p-4 shadow-lg', done ? 'bg-emerald-700' : 'bg-white')}>
          {isMeasuring ? (
            <>
              <p role="status" className={cx('text-lg font-semibold', done && 'text-white')}>
                {refused ?? (walking && !measuring?.trouble ? walking : says(measuring, done, wifi, nameOf))}
              </p>
              {can && !spot && !refused && !measuring?.trouble && (
                <button type="button" onClick={() => start(level)} className="min-h-12 rounded-full bg-blue-600 px-4 font-semibold text-white active:bg-blue-700">
                  Follow me as I walk
                </button>
              )}
              {following && (
                <div className="flex justify-between gap-4 font-semibold text-blue-600">
                  <button type="button" onClick={following.again} className="min-h-11">
                    Place me again
                  </button>
                  <button type="button" onClick={following.end} className="min-h-11">
                    Stop following
                  </button>
                </div>
              )}
              {done && (
                <div className="rounded-xl bg-white px-4 py-1">
                  <Signals rows={rowsOf(measuring.place!, accessPoints)} done />
                </div>
              )}
              {!spot && !following && measurements.length > 0 && (
                <button type="button" onClick={() => setStartingOver(true)} className="min-h-11 self-start font-semibold text-blue-600">
                  Start over
                </button>
              )}
            </>
          ) : measurements.length === 0 ? (
            <p role="status">Tap Measure on a phone that is on {wifi}.</p>
          ) : (
            <>
              <div role="group" aria-label="Access point" className="-mx-4 flex gap-2 overflow-x-auto px-4">
                <Chip on={!chosen} onClick={() => setAccessPoint(undefined)}>
                  Best
                </Chip>
                {accessPoints.map(({ id, name }) => (
                  <Chip key={id} on={chosen === id} onClick={() => setAccessPoint(id)}>
                    {name}
                  </Chip>
                ))}
              </div>
              <div className="flex items-center justify-between gap-4">
                <Scale />
                {bands.length > 1 && <Segmented small aria-label="Band" options={bands.map(bandText)} value={bandText(band)} onChange={(text) => setBand(bands.find((b) => bandText(b) === text)!)} />}
              </div>
              <Key signals={dots.map((d) => d.signal)} />
              {missing.length > 0 && <p role="status">Measure near {listed(missing, 'and')}.</p>}
            </>
          )}
        </section>
      </div>
      {isMeasuring && spot && !measuring?.place?.done && (
        <MeasuringScreen
          says={refused ?? says(measuring, true, wifi, nameOf)}
          secondsLeft={refused || measuring?.trouble ? undefined : measuring?.place?.seconds_left}
          onCancel={() => stand(undefined)}
        >
          <Signals rows={rowsOf(measuring?.place ?? { signals: [] }, accessPoints)} done={false} />
        </MeasuringScreen>
      )}
      <ConfirmDialog
        open={startingOver}
        title="Remove all measured places?"
        action="Remove"
        onConfirm={() => write(api.DELETE('/api/v1/floor-plans/measurements')).then(() => setStartingOver(false))}
        onCancel={() => setStartingOver(false)}
      >
        The heatmaps go with them.
      </ConfirmDialog>
    </>
  )
}

const bandText = (band: Band) => `${band} GHz`

/** The access points that can have a heatmap, by name: those the owner trusts, and the router where its own Wi-Fi was measured. */
function useAccessPoints(floorPlans: FloorPlans): AccessPoint[] {
  const infrastructure = useLive('infrastructure')
  // The infrastructure changes every few seconds and these seldom do: the same ones until then, so that no heatmap is made again.
  const now = useMemo(() => {
    const measured = new Set(floorPlans.status.measurements.flatMap((m) => m.signals.map((s) => s.access_point)))
    const all = (infrastructure ?? [])
      .filter((i) => measured.has(i.id) || (i.spec.kind === 'access_point' && !apartIn(i)))
      .map((i) => ({ id: i.id, name: i.spec.name, measurable: !!i.status.adoption?.radio?.capabilities?.measures_coverage }))
      .sort((a, b) => a.name.localeCompare(b.name))
    return JSON.stringify(all)
  }, [infrastructure, floorPlans])
  return useMemo(() => JSON.parse(now) as AccessPoint[], [now])
}

/** The place on a plan where the phone is just now, if that is sure. */
function placeOf(following: Following, all: Laid[]) {
  const { asks, at, level } = following.now()
  if (asks || !at) return undefined
  const on = planAt(all.filter((p) => p.level === level), at)
  return on && { plan: on.id, ...on.part }
}

const NEVER = () => () => {}

/** What to do now while the phone is followed, live. */
function useWalking(following: Following | undefined, here: () => object | undefined, found: boolean): string | undefined {
  return useSyncExternalStore(following?.subscribe ?? NEVER, () => following && saysWalking(following.now(), !!here(), found))
}

/** Where the phone is, as a blue dot that points where it does. Grey while that isn't sure, with what to do. */
function You({ following, level, screen, says }: { following: Following; level: number; screen: (at: Pt) => Pt; says: string | undefined }) {
  const now = useSyncExternalStore(following.subscribe, following.now)
  if (!now.at || now.level !== level) return null
  const { x, y } = screen(now.at)
  return (
    <>
      <svg role="img" aria-label="You" className="pointer-events-none absolute size-12 -translate-1/2" style={{ left: x, top: y }} viewBox="-24 -24 48 48">
        {now.heading !== undefined && <path d="M-9-9 0-22 9-9z" transform={`rotate(${(now.heading * 180) / Math.PI})`} className="fill-blue-600" />}
        <circle r={10} strokeWidth={3} className={cx('stroke-white', now.asks ? 'fill-slate-500' : 'fill-blue-600')} />
      </svg>
      {now.asks && (
        <p
          aria-hidden="true"
          className={cx('pointer-events-none absolute w-max max-w-56 -translate-x-1/2 rounded-xl bg-slate-900 px-3 py-2 text-center font-semibold text-white shadow-lg', y > BUBBLE && '-translate-y-full')}
          style={{ left: `clamp(7.25rem, ${x}px, calc(100% - 7.25rem))`, top: y > BUBBLE ? y - 18 : y + 18 }}
        >
          {says}
        </p>
      )}
    </>
  )
}

/** A place that was measured: a tap, Enter or Space opens it. */
function Dot({ at, label, signal, onOpen }: { at: Pt; label: string; signal: Signal | undefined; onOpen?: () => void }) {
  return (
    <g role="listitem">
      <g
        role="button"
        tabIndex={onOpen ? 0 : -1}
        aria-label={label}
        aria-disabled={!onOpen || undefined}
        transform={`translate(${at.x},${at.y})`}
        onClick={onOpen}
        onKeyDown={(e) => {
          if (e.key !== 'Enter' && e.key !== ' ') return
          e.preventDefault()
          onOpen?.()
        }}
        className={cx('outline-none focus-visible:[&>circle:first-child]:stroke-blue-600', onOpen && 'pointer-events-auto cursor-pointer')}
      >
        <title>{label}</title>
        {/* Room for a finger. */}
        <circle r={18} fill="transparent" />
        <Shape signal={signal} />
      </g>
    </g>
  )
}

/** A dot, grey while it is of no signal in particular. */
function Shape({ signal }: { signal: (Pick<Signal, 'heard_by'> & Partial<Signal>) | undefined }) {
  const colour = signal?.signal_dbm === undefined ? '#64748b' : `rgb(${colourOf(signal.signal_dbm).join(' ')})`
  return (
    <>
      {/* Its colour is much the same as the heatmap's round it, so it is outlined. */}
      <circle r={9} fill="white" stroke={INK} strokeWidth={1.5} />
      {signal?.heard_by === 'access_point' && <circle r={5} fill="white" stroke={colour} strokeWidth={3} />}
      {signal?.heard_by === 'phone' && <circle r={6.5} fill={colour} />}
      {!signal && <circle r={6.5} fill="#cbd5e1" />}
    </>
  )
}

function Chip({ on, onClick, children }: { on: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" aria-pressed={on} onClick={onClick} className={cx('min-h-10 shrink-0 rounded-full px-4 text-sm font-semibold whitespace-nowrap', on ? 'bg-blue-600 text-white' : 'bg-slate-100 text-slate-700 active:bg-slate-200')}>
      {children}
    </button>
  )
}

/** Which colour is which signal. */
function Scale() {
  const [weak, strong] = [RAMP[0][0], RAMP.at(-1)![0]]
  const stops = RAMP.map(([dbm, colour]) => `${colour} ${((dbm - weak) / (strong - weak)) * 100}%`)
  return (
    <div className="flex min-w-0 flex-1 items-center gap-2 text-sm whitespace-nowrap text-slate-600 tabular-nums">
      <span>−{-weak}</span>
      <span aria-hidden="true" className="h-3 min-w-8 flex-1 rounded-full" style={{ background: `linear-gradient(to right, ${stops.join(', ')})` }} />
      <span>{dbmText(strong)}</span>
    </div>
  )
}

/** What the dots mean, once they aren't all alike. */
function Key({ signals }: { signals: (Signal | undefined)[] }) {
  const has = (heard: Signal['heard_by'] | undefined) => signals.some((s) => s?.heard_by === heard)
  const kinds = [
    { heard: 'phone', text: 'Heard by the phone' },
    { heard: 'access_point', text: 'Heard by the access point' },
    { heard: undefined, text: 'Not measured' },
  ] as const
  const there = kinds.filter(({ heard }) => has(heard))
  if (!there.some(({ heard }) => heard !== 'phone')) return null
  return (
    <ul className="flex flex-wrap gap-x-4 gap-y-1 text-sm text-slate-600">
      {there.map(({ heard, text }) => (
        <li key={text} className="flex items-center gap-1.5">
          <svg viewBox="-10 -10 20 20" className="size-4" aria-hidden="true">
            <Shape signal={heard && { heard_by: heard }} />
          </svg>
          {text}
        </li>
      ))}
    </ul>
  )
}

/** Each access point's signals at a place. Until it is `done`, one with none may still come. */
function Signals({ rows, done }: { rows: Row[]; done: boolean }) {
  return (
    <ul className="max-h-44 divide-y divide-slate-100 overflow-y-auto">
      {rows.map(({ id, name, signals }) => (
        <li key={id} className="flex items-baseline justify-between gap-4 py-2">
          <span className="min-w-0 truncate">{name}</span>
          <span className="shrink-0 text-right text-sm text-slate-600 tabular-nums">
            {signals.map((s) => (
              <span key={s.band} className="block">
                {bandText(s.band)} · {dbmText(s.signal_dbm)}
                {s.heard_by === 'access_point' && <span className="block text-xs text-slate-500">Heard by the access point</span>}
              </span>
            ))}
            {signals.length === 0 && (done ? 'Not measured' : '…')}
          </span>
        </li>
      ))}
    </ul>
  )
}

/** Everything measured at one place. */
function PlaceSheet({ id, open, onClose }: { id: string } & SheetProps) {
  const floorPlans = useLive('floor_plans')?.[0]
  const live = floorPlans?.status.measurements.find((m) => m.id === id)
  // Kept while the sheet slides away, once it is removed.
  const [measurement, setMeasurement] = useState<Measurement | undefined>(live)
  if (live && live !== measurement) setMeasurement(live)
  const accessPoints = useAccessPoints(floorPlans ?? { spec: { plans: [], places: [] }, status: { images: [], measurements: [] } })
  if (!measurement) return null
  const remove = async () => {
    const { refusal } = await write(api.DELETE('/api/v1/floor-plans/measurements/{id}', { params: { path: { id } } }))
    if (!refusal) onClose()
  }
  return (
    <BottomSheet
      open={open}
      onClose={onClose}
      label="Measured place"
      actions={[{ label: 'Remove', onClick: remove }]}
    >
      <h2 className="text-xl font-bold">Measured place</h2>
      {measurement.measured_at && <p className="text-slate-500">{WHEN.format(new Date(measurement.measured_at))}</p>}
      <div className="mt-4 rounded-2xl bg-white px-4 py-1 shadow-sm">
        <Signals rows={rowsOf(measurement, accessPoints)} done />
      </div>
    </BottomSheet>
  )
}
