// What someone sees while the page follows their phone through the home (#523, useFollowing.ts): a blue dot where
// they are, and a card with what to do now and its buttons.
//
// They say where they are with a pin that stands still in the middle while the map goes under it, from near by:
// a fingertip on the whole map covers half a room. It is the same the first time as when they see that the dot is
// off, which they can put right whenever they like, by the button or a tap on the map where they really are.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type RefObject } from 'react'
import { cx } from '../../ui/cx'
import { saysWalking } from './coverage'
import type { Pt } from './layout'
import type { Eye } from './NetworkMap'
import type { Following } from './useFollowing'

const NEVER = () => () => {}
/** How long the dot takes to get most of the way to where the phone is, in milliseconds: no hand is quite still. */
const GLIDES = 120

export type Placing = {
  /** There is a pin to put where they stand. */
  pin: boolean
  /** They put it there though nothing was asked, and may leave it. */
  correcting: boolean
  tap: (at: Pt) => void
  correct: () => void
  cancel: () => void
  here: () => void
}

/** How whoever walks says where they are, and the map that goes along with them meanwhile. */
export function usePlacing(following: Following | undefined, eye: RefObject<Eye | null>, level: number): Placing {
  const asked = useSyncExternalStore(following?.subscribe ?? NEVER, () => following?.now().asks?.to)
  // After the first time there is somewhere to begin from.
  const begun = useSyncExternalStore(following?.subscribe ?? NEVER, () => !!following?.now().at)
  const [pinned, setPinned] = useState<Following>()
  const can = !!following && (!asked || asked === 'place')
  const pin = can && (pinned === following || (asked === 'place' && begun))

  useEffect(() => {
    if (!following || pin) return
    return following.subscribe(() => {
      const { at } = following.now()
      if (at) eye.current?.keep(at)
    })
  }, [following, pin, eye])

  useEffect(() => {
    const map = eye
    return following && (() => map.current?.whole())
  }, [following, eye])

  // Felt by whoever looks where they walk.
  const before = useRef(asked)
  useEffect(() => {
    if (begun && asked !== before.current && (asked === 'look' || asked === 'place')) navigator.vibrate?.(200)
    before.current = asked
  }, [asked, begun])

  return {
    pin,
    correcting: pin && !asked,
    tap: (at) => {
      if (!can) return
      setPinned(following)
      eye.current?.look(at)
    },
    correct: () => {
      setPinned(following)
      const at = following?.now().at
      if (at) eye.current?.look(at)
    },
    cancel: () => setPinned(undefined),
    here: () => {
      const at = eye.current?.middle()
      if (at && following?.here(at, level)) setPinned(undefined)
    },
  }
}

/** What to do now, and how to say where they are. `trouble` is why nothing is measured, which goes first. */
export function FollowingCard({ following, placing, on, found, trouble }: { following: Following; placing: Placing; on: () => boolean; found: boolean; trouble: string | undefined }) {
  const now = useSyncExternalStore(following.subscribe, following.now)
  const { asks } = now
  const dark = !trouble && asks?.to === 'look'
  const plain = cx('min-h-12 flex-1 rounded-full px-4 font-semibold', dark ? 'bg-white/15 text-white active:bg-white/25' : 'bg-slate-100 text-slate-800 active:bg-slate-200')
  return (
    <section aria-label="Coverage" className={cx('pointer-events-auto flex w-full max-w-md flex-col gap-4 rounded-3xl p-5 shadow-xl transition-colors', dark ? 'bg-slate-900 text-white' : 'bg-white')}>
      <p role="status" className="text-center text-xl font-semibold text-balance">
        {trouble ?? saysWalking(now, placing.pin, on(), found)}
      </p>
      {asks?.to === 'walk' && !trouble && (
        <div aria-hidden="true" className="h-2 overflow-hidden rounded-full bg-slate-200">
          <div className="h-full rounded-full bg-blue-600 transition-[width] duration-300" style={{ width: `${100 * asks.part}%` }} />
        </div>
      )}
      <div className="flex gap-3">
        {placing.correcting ? (
          <button type="button" onClick={placing.cancel} className={plain}>
            Cancel
          </button>
        ) : (
          <button type="button" onClick={following.end} className={plain}>
            Stop following
          </button>
        )}
        {placing.pin ? (
          <button type="button" onClick={placing.here} className="min-h-12 flex-1 rounded-full bg-blue-600 px-4 font-semibold text-white active:bg-blue-700">
            I’m here
          </button>
        ) : (
          !asks && (
            <button type="button" onClick={placing.correct} className={plain}>
              Correct my place
            </button>
          )
        )}
      </div>
    </section>
  )
}

/** Where the phone is, as a blue dot with a beam the way it points. Grey while that isn't sure. */
export function You({ following, level, screen }: { following: Following; level: number; screen: (at: Pt) => Pt }) {
  const now = useSyncExternalStore(following.subscribe, following.now)
  const { at, heading } = useGliding(following)
  if (!at || now.level !== level) return null
  const { x, y } = screen(at)
  return (
    <svg role="img" aria-label="You" className="pointer-events-none absolute size-24 -translate-1/2" style={{ left: x, top: y }} viewBox="-48 -48 96 96">
      <defs>
        <radialGradient id="beam" gradientUnits="userSpaceOnUse" cx={0} cy={0} r={46}>
          <stop offset="20%" stopColor="#2563eb" stopOpacity={0.6} />
          <stop offset="100%" stopColor="#2563eb" stopOpacity={0} />
        </radialGradient>
      </defs>
      {heading !== undefined && <path d="M0 0-23-40A46 46 0 0 1 23-40z" transform={`rotate(${(heading * 180) / Math.PI})`} fill="url(#beam)" />}
      <circle r={13} cy={1} className="fill-slate-900/20" />
      <circle r={11} strokeWidth={3} className={cx('stroke-white transition-colors', now.asks ? 'fill-slate-400' : 'fill-blue-600')} />
    </svg>
  )
}

/** Where the dot is drawn: it glides to where the phone is, a correction too. */
function useGliding(following: Following) {
  const [shown, setShown] = useState<{ at?: Pt; heading?: number }>({})
  const step = useCallback(
    (ms: number) =>
      setShown((was) => {
        const { at, heading } = following.now()
        const part = 1 - Math.exp(-ms / GLIDES)
        if (!at || !was.at) return was.at === at && was.heading === heading ? was : { at, heading }
        if (was.at.x === at.x && was.at.y === at.y && was.heading === heading) return was
        const turn = heading === undefined || was.heading === undefined ? 0 : Math.atan2(Math.sin(heading - was.heading), Math.cos(heading - was.heading))
        // Near enough is there, so that one at rest isn't drawn again and again.
        if (Math.hypot(at.x - was.at.x, at.y - was.at.y) < 0.05 && Math.abs(turn) < 0.005) return { at, heading }
        return {
          at: { x: was.at.x + (at.x - was.at.x) * part, y: was.at.y + (at.y - was.at.y) * part },
          heading: heading === undefined || was.heading === undefined ? heading : was.heading + turn * part,
        }
      }),
    [following],
  )
  useEffect(() => {
    let last = performance.now()
    let raf = 0
    const tick = (t: number) => {
      step(Math.max(0, t - last))
      last = t
      raf = requestAnimationFrame(tick)
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [step])
  return shown
}

/** The pin, its tip at `at`. */
export function Pin({ at }: { at: Pt }) {
  return (
    <svg role="img" aria-label="Pin" className="pointer-events-none absolute h-16 w-12 -translate-x-1/2 -translate-y-14 drop-shadow-lg" style={{ left: at.x, top: at.y }} viewBox="-24 -56 48 64">
      <ellipse rx={7} ry={3} className="fill-slate-900/40" />
      <path d="M0 0C-4-14-18-20-18-36A18 18 0 0 1 18-36C18-20 4-14 0 0z" strokeWidth={2.5} className="fill-blue-600 stroke-white" />
      <circle cy={-36} r={6.5} className="fill-white" />
    </svg>
  )
}
