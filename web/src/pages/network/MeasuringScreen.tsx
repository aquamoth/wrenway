// What fills the screen while the phone measures at a place (#421), to be read at arm's length: amber, with
// a ring that runs out. The ring is how long it takes at most; most places are done sooner. It goes by
// itself once the place is done, so that the next can be tapped at once.
//
// Cancel, Esc and the browser's Back leave the place unmeasured.
import { useEffect, useRef, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useBackCloses } from '../../ui/back'

/** The longest a place takes, in seconds, as the appliance has it (`TELLS_LATE` in crates/core/src/measuring.rs). */
const LONGEST = 45
const RADIUS = 52
const LENGTH = 2 * Math.PI * RADIUS

export function MeasuringScreen({ says, secondsLeft, onCancel, children }: {
  says: string
  /** None while it isn't known, or nothing is measured now. */
  secondsLeft?: number
  onCancel: () => void
  /** What was heard there so far. */
  children: ReactNode
}) {
  const dialog = useRef<HTMLDivElement>(null)
  useBackCloses(true, onCancel)
  const cancel = useRef(onCancel)
  useEffect(() => {
    cancel.current = onCancel
  })
  useEffect(() => {
    dialog.current?.focus()
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') cancel.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  return createPortal(
    <div
      ref={dialog}
      tabIndex={-1}
      role="dialog"
      aria-modal="true"
      aria-label="Measuring"
      data-open
      className="pt-safe pb-safe fixed inset-0 z-40 flex flex-col items-center overflow-y-auto bg-amber-400 text-slate-900 outline-none"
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
              strokeDashoffset={LENGTH * (1 - (secondsLeft ?? LONGEST) / LONGEST)}
              className="transition-[stroke-dashoffset] duration-1000 ease-linear"
            />
          </svg>
          <div className="absolute inset-0 flex items-center justify-center">
            {secondsLeft !== undefined && (
              <span role="timer" aria-label="Seconds left" className="text-7xl font-bold tabular-nums">
                {secondsLeft}
              </span>
            )}
          </div>
        </div>
        <p role="status" className="text-center text-3xl font-bold text-balance">
          {says}
        </p>
        <div className="w-full rounded-2xl bg-white px-4 py-1">{children}</div>
        <button type="button" onClick={onCancel} className="min-h-14 w-full rounded-2xl bg-white text-lg font-bold active:bg-amber-50">
          Cancel
        </button>
      </div>
    </div>,
    document.body,
  )
}
