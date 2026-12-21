// A port's lamps on a hub's front panel (#341), as on an RJ45 jack: small square lamps in its corners.
// Upper left, its link: green while it has one, dark otherwise. Upper right, its traffic: blinking
// while it carries any (`status.ports[].traffic`, #340), faster the more it carries, dark while idle
// or unknown. Lower right, its PoE where it has PoE: yellow while on, unlit (a dark amber, a yellow LED
// that is off) while off, blinking until the switch has followed a change. A lamp that blinks goes
// between its unlit and lit colours: it never disappears. Every PoE lamp blinks in step with every
// other, however long apart their changes began; traffic lamps each keep their own pace.
import { useLayoutEffect, useRef, type CSSProperties } from 'react'
import { cx } from '../ui/cx'
import type { PoeState } from './poe'

const LINK = { lit: '#3ddc84', dark: '#1d3b2a' }
const POE = { lit: '#f2c94c', dark: '#5c4a1a' }

/** Traffic below this, in bits per second, leaves the traffic lamp dark. */
const IDLE_BPS = 1000

/** How long one blink of the traffic lamp takes for `bps`: slower for a trickle, quicker for a flood. */
export function blinkMs(bps: number): number {
  return Math.round(Math.max(80, 900 - Math.log10(bps) * 90))
}

export function PortLamps({ linked, bps, poe }: { linked: boolean; bps?: number; poe?: PoeState }) {
  const busy = linked && bps !== undefined && bps >= IDLE_BPS
  return (
    <>
      <Lamp at="top-[3px] left-[3px]" colours={LINK} lit={linked} data={{ 'data-link': linked ? 'up' : 'down' }} />
      <Lamp at="top-[3px] right-[3px]" colours={LINK} lit={false} blinkMs={busy ? blinkMs(bps) : undefined} data={{ 'data-traffic': busy ? 'busy' : 'idle' }} />
      {poe && (
        <Lamp
          at="right-[3px] bottom-[3px]"
          colours={POE}
          lit={poe.on}
          blinkMs={poe.changing ? 1000 : undefined}
          inStep
          data={{ 'data-poe': poe.on ? 'on' : 'off', 'data-changing': poe.changing || undefined }}
        />
      )}
    </>
  )
}

/**
 * One lamp at `at`, `lit` or not; while it blinks it goes from lit to unlit and back every `blinkMs`,
 * `inStep` with the page's clock, so every lamp that blinks so blinks together.
 */
function Lamp({ at, colours, lit, blinkMs, inStep, data }: { at: string; colours: { lit: string; dark: string }; lit: boolean; blinkMs?: number; inStep?: boolean; data: Record<string, string | boolean | undefined> }) {
  const lamp = useRef<HTMLSpanElement>(null)
  useLayoutEffect(() => {
    // Its blink started from the page's first moment, as every other's.
    if (inStep && blinkMs) lamp.current?.getAnimations?.().forEach((blink) => (blink.startTime = 0))
  }, [inStep, blinkMs])
  const style = { '--lamp-lit': colours.lit, '--lamp-dark': colours.dark, animationDuration: blinkMs && `${blinkMs}ms` } as CSSProperties
  return <span ref={lamp} aria-hidden="true" {...data} className={cx('absolute size-[5px] rounded-[1px] ring-1 ring-black/50', at, blinkMs ? 'lamp-blink' : lit ? 'lamp-lit' : 'lamp-dark')} style={style} />
}
