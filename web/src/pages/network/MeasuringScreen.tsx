// What fills the screen while the phone measures at a place (#421), to be read at arm's length: amber with
// a ring that runs out while whoever holds it stands still, green once they can move on. The ring is how
// long it takes at most; most places are done sooner. The phone also buzzes as one is, where it can.
//
// Cancel, Esc and the browser's Back leave the place unmeasured; on the green one they go on to the next.
import { useEffect, useRef, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useBackCloses } from '../../ui/back'
import { cx } from '../../ui/cx'

/** The longest a place takes, in seconds, as the appliance has it (`TELLS_LATE` in crates/core/src/measuring.rs). */
const LONGEST = 30
const RADIUS = 52
const LENGTH = 2 * Math.PI * RADIUS

export function MeasuringScreen({ says, done, secondsLeft, onClose, children }: {
  says: string
  done: boolean
  /** None while it isn't known, or nothing is measured now. */
  secondsLeft?: number
  onClose: () => void
  /** What was heard there so far. */
  children: ReactNode
}) {
  const dialog = useRef<HTMLDivElement>(null)
  useBackCloses(true, onClose)
  const close = useRef(onClose)
  useEffect(() => {
    close.current = onClose
  })
  useEffect(() => {
    dialog.current?.focus()
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') close.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  useEffect(() => {
    if (done) navigator.vibrate?.(300)
  }, [done])

  return createPortal(
    <div
      ref={dialog}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-label="Measuring"
      data-open
      className={cx('pt-safe pb-safe fixed inset-0 z-40 flex flex-col items-center overflow-y-auto outline-none transition-colors duration-300', done ? 'bg-emerald-700 text-white' : 'bg-amber-400 text-slate-900')}
    >
      <div className="m-auto flex w-full max-w-sm flex-col items-center gap-6 px-6 py-8">
        <div className="relative size-56 max-h-[35dvh] max-w-[35dvh]">
          <svg viewBox="0 0 120 120" className="size-full -rotate-90" fill="none" strokeWidth={12} stroke="currentColor" aria-hidden="true">
            <circle cx={60} cy={60} r={RADIUS} className="opacity-20" />
            <circle
              cx={60}
              cy={60}
              r={RADIUS}
              strokeDasharray={LENGTH}
              strokeDashoffset={done ? 0 : LENGTH * (1 - (secondsLeft ?? LONGEST) / LONGEST)}
              className={cx(!done && 'transition-[stroke-dashoffset] duration-1000 ease-linear')}
            />
          </svg>
          <div className="absolute inset-0 flex items-center justify-center">
            {done ? (
              <svg viewBox="0 0 24 24" className="size-1/2" fill="none" stroke="currentColor" strokeWidth={3} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M5 13l5 5L19 7" />
              </svg>
            ) : (
              secondsLeft !== undefined && (
                <span role="timer" aria-label="Seconds left" className="text-7xl font-bold tabular-nums">
                  {secondsLeft}
                </span>
              )
            )}
          </div>
        </div>
        <p role="status" className="text-center text-3xl font-bold text-balance">
          {says}
        </p>
        <div className="w-full rounded-2xl bg-white px-4 py-1 text-slate-900 empty:hidden">{children}</div>
        <button type="button" onClick={onClose} className={cx('min-h-14 w-full rounded-2xl bg-white text-lg font-bold', done ? 'text-emerald-700 active:bg-emerald-50' : 'text-slate-900 active:bg-amber-50')}>
          {done ? 'Next place' : 'Cancel'}
        </button>
      </div>
    </div>,
    document.body,
  )
}
