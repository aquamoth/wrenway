// How far something the router does by itself is, at the foot of its item's sheet, in the place of the
// button that started it and as tall: a ring with the percentage in it, and what is under way beside it.
// The step under way, when it has steps, shows on hover, or once the ring is tapped.
import { cx } from './cx'

/** The ring's radius and length, in its 56-unit square. */
const RADIUS = 22
const LENGTH = 2 * Math.PI * RADIUS

export function ProgressRing({ label, done, total = 100, step }: {
  /** What is under way, such as "Adopting". */
  label: string
  done: number
  total?: number
  step?: string
}) {
  const percent = Math.round((done / total) * 100)
  return (
    <div className="flex items-center gap-3">
      <div
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={total}
        aria-valuenow={done}
        aria-valuetext={step ?? `${percent}%`}
        tabIndex={step ? 0 : undefined}
        className={cx('group relative size-14 shrink-0 rounded-full', step && 'outline-none focus-visible:ring-2 focus-visible:ring-blue-500')}
      >
        <svg viewBox="0 0 56 56" className="size-14 -rotate-90" aria-hidden="true">
          <circle cx="28" cy="28" r={RADIUS} fill="none" strokeWidth="6" className="stroke-slate-200" />
          <circle
            cx="28"
            cy="28"
            r={RADIUS}
            fill="none"
            strokeWidth="6"
            strokeLinecap="round"
            strokeDasharray={LENGTH}
            strokeDashoffset={LENGTH * (1 - done / total)}
            className="stroke-blue-600 transition-[stroke-dashoffset] duration-500"
          />
        </svg>
        <span className="absolute inset-0 flex items-center justify-center text-xs font-bold text-slate-700" aria-hidden="true">
          {percent}%
        </span>
        {step && (
          <span
            role="tooltip"
            className="pointer-events-none absolute bottom-full left-0 z-10 mb-2 hidden rounded-lg bg-slate-800 px-2 py-1 text-xs whitespace-nowrap text-white group-hover:block group-focus:block"
          >
            {step}
          </span>
        )}
      </div>
      <p className="font-bold">{label}</p>
    </div>
  )
}
