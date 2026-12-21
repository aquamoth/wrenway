// PROTOTYPE (research/port-lamps-prototype, #337 follow-up): three ways to draw a switch's ports with
// lamps, switchable by `?lamps=A|B|C` from a floating bar. Throwaway: never merged.
//
// A: one lamp, the PoE dot, softer and smaller; the port's colour is its link, as now.
// B: two square lamps, as on an RJ45 jack: link/activity (flickers with traffic) top left, PoE top right.
// C: three square lamps in a row: link, activity, PoE.
//
// Traffic is simulated. `turning=1` shows the selected port's PoE as under way, blinking.
import { useEffect, useState, useSyncExternalStore } from 'react'
import type { Infrastructure } from '../api/client'
import type { Face } from '../pages/network/models'
import { ATTENTION } from '../pages/network/shapes'
import { cx } from '../ui/cx'
import { poeState } from './poe'
import type { PortView } from './ports'

export const VARIANTS = ['A', 'B', 'C'] as const
export type Variant = (typeof VARIANTS)[number]
const NAMES: Record<Variant, string> = { A: 'One lamp: PoE dot', B: 'Two lamps: link/activity + PoE', C: 'Three lamps: link, activity, PoE' }

// Colours: a yellow LED lit and unlit, a green LED lit and unlit.
const POE_LIT = '#f2c94c'
const POE_DARK = '#5c4a1a'
const LINK_LIT = '#3ddc84'
const LINK_DARK = '#1d3b2a'
const GREEN = '#10b981'

const listeners = new Set<() => void>()
const subscribe = (f: () => void) => {
  listeners.add(f)
  window.addEventListener('popstate', f)
  return () => {
    listeners.delete(f)
    window.removeEventListener('popstate', f)
  }
}
const search = () => window.location.search
function setParam(name: string, value: string | null) {
  const params = new URLSearchParams(window.location.search)
  if (value == null) params.delete(name)
  else params.set(name, value)
  const query = params.toString()
  window.history.replaceState(window.history.state, '', `${window.location.pathname}${query ? `?${query}` : ''}${window.location.hash}`)
  listeners.forEach((f) => f())
}

export function usePrototype(): { variant: Variant; turning: boolean } {
  const query = useSyncExternalStore(subscribe, search)
  const params = new URLSearchParams(query)
  const wanted = params.get('lamps')
  const variant = (VARIANTS as readonly string[]).includes(wanted ?? '') ? (wanted as Variant) : 'A'
  return { variant, turning: params.get('turning') === '1' }
}

/** Simulated traffic per port, in bits per second, that drifts every few seconds. */
function useTraffic(ports: PortView[]): Record<number, number> {
  const [tick, setTick] = useState(0)
  useEffect(() => {
    const id = setInterval(() => setTick((t) => t + 1), 4000)
    return () => clearInterval(id)
  }, [])
  const rates: Record<number, number> = {}
  for (const p of ports) {
    if (!p.far) continue
    const seed = Math.sin(p.port * 12.9898 + tick * 78.233) * 43758.5453
    const r = seed - Math.floor(seed)
    // Some ports idle, most a little, a few a lot: 0 to 1 Gbit/s on a log scale.
    rates[p.port] = r < 0.15 ? 0 : Math.round(10 ** (3 + r * 6))
  }
  return rates
}

/** How fast a lamp flickers for `bps`: none when idle, faster with more traffic. */
function flicker(bps: number | undefined): string | undefined {
  if (!bps) return undefined
  const ms = Math.max(70, 900 - Math.log10(bps) * 90)
  return `act-flicker ${Math.round(ms)}ms steps(1, end) infinite`
}

function Lamp({ lit, on, off, animation, blink, square, title }: { lit: boolean; on: string; off: string; animation?: string; blink?: boolean; square?: boolean; title?: string }) {
  return (
    <span
      aria-hidden="true"
      title={title}
      className={cx('block size-[5px] ring-1 ring-black/50', square ? 'rounded-[1px]' : 'rounded-full', blink && 'motion-safe:animate-blink')}
      style={{ background: lit ? on : off, boxShadow: lit ? `0 0 3px ${on}` : undefined, animation: blink ? undefined : animation }}
    />
  )
}

/** One port's face in `variant`. */
export function PortFace({
  variant,
  item,
  p,
  face,
  selected,
  turning,
  rate,
  onClick,
  label,
}: {
  variant: Variant
  item: Infrastructure
  p: PortView
  face: Face
  selected: boolean
  turning: boolean
  rate: number | undefined
  onClick: () => void
  label: React.ReactNode
}) {
  const state = p.poe && poeState(item, p.port, p.poe)
  const poe = state && { on: turning ? !state.on : state.on, changing: turning || state.changing }
  const linked = !!p.far
  const base = 'relative flex aspect-square w-full items-center justify-center rounded-md text-xs font-semibold'
  const outline = selected && 'outline-2 outline-offset-2 outline-blue-600'
  if (variant === 'A') {
    const fill = p.anomaly ? ATTENTION : linked ? GREEN : face.port
    return (
      <button type="button" aria-label={`Port ${p.port}`} aria-pressed={selected} onClick={onClick} className={cx(base, outline)} style={{ background: fill, color: linked ? '#ffffff' : face.label }}>
        {label}
        {poe && (
          <span className="absolute top-[3px] right-[3px]">
            <Lamp lit={poe.on} on={POE_LIT} off={POE_DARK} blink={poe.changing} />
          </span>
        )}
      </button>
    )
  }
  // B and C: a dark jack, its lamps telling link, traffic and PoE.
  const jack = { background: face.port, color: face.label, boxShadow: p.anomaly ? `inset 0 0 0 2px ${ATTENTION}` : undefined }
  const act = linked ? flicker(rate) : undefined
  return (
    <button type="button" aria-label={`Port ${p.port}`} aria-pressed={selected} onClick={onClick} className={cx(base, outline)} style={jack}>
      {label}
      {variant === 'B' ? (
        <>
          <span className="absolute top-[3px] left-[3px]">
            <Lamp square lit={linked} on={LINK_LIT} off={LINK_DARK} animation={act} title="Link" />
          </span>
          {poe && (
            <span className="absolute top-[3px] right-[3px]">
              <Lamp square lit={poe.on} on={POE_LIT} off={POE_DARK} blink={poe.changing} title="PoE" />
            </span>
          )}
        </>
      ) : (
        <span className="absolute inset-x-0 top-[3px] flex justify-center gap-[3px]">
          <Lamp square lit={linked} on={LINK_LIT} off={LINK_DARK} title="Link" />
          <Lamp square lit={linked && !!rate} on={LINK_LIT} off={LINK_DARK} animation={act} title="Activity" />
          {poe && <Lamp square lit={poe.on} on={POE_LIT} off={POE_DARK} blink={poe.changing} title="PoE" />}
        </span>
      )}
    </button>
  )
}

export { useTraffic }

/** The floating bar that switches variants, and the "turning" demo. */
export function LampsSwitcher() {
  const { variant, turning } = usePrototype()
  const at = VARIANTS.indexOf(variant)
  const go = (step: number) => setParam('lamps', VARIANTS[(at + step + VARIANTS.length) % VARIANTS.length])
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement | null
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable)) return
      if (e.key === 'ArrowLeft') go(-1)
      if (e.key === 'ArrowRight') go(1)
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  })
  return (
    <div className="fixed bottom-24 left-1/2 z-[100] flex -translate-x-1/2 items-center gap-2 rounded-full bg-fuchsia-700 px-3 py-1.5 text-sm text-white shadow-lg">
      <button type="button" aria-label="Previous variant" onClick={() => go(-1)} className="px-2">
        ‹
      </button>
      <span className="font-semibold whitespace-nowrap">
        {variant} ({NAMES[variant]})
      </span>
      <button type="button" aria-label="Next variant" onClick={() => go(1)} className="px-2">
        ›
      </button>
      <label className="ml-2 flex items-center gap-1 whitespace-nowrap">
        <input type="checkbox" checked={turning} onChange={(e) => setParam('turning', e.target.checked ? '1' : null)} />
        Turning
      </label>
    </div>
  )
}
