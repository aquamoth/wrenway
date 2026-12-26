// A checkbox that turns one cell of a grid on or off at a tap (#454): a rounded square with a tick while it
// is on. Its target is the whole cell, for a thumb. One that nobody changes is grayed out, with why as its
// tooltip, and still shows whether it is on.
import { cx } from './cx'
import { blocked } from './send'

export function Tick({ label, on, hint, onChange }: {
  /** Names it for a screen reader. */
  label: string
  on: boolean
  /** Why a tap is ruled out, if it is. */
  hint?: string
  onChange: (on: boolean) => void
}) {
  return (
    <span className="relative flex size-full items-center justify-center">
      <input
        type="checkbox"
        aria-label={label}
        checked={on}
        {...blocked(hint)}
        disabled={!!hint}
        onChange={() => onChange(!on)}
        className="peer absolute inset-0 z-10 size-full cursor-pointer appearance-none opacity-0 disabled:cursor-not-allowed"
      />
      <span
        aria-hidden="true"
        className={cx(
          'flex size-6 items-center justify-center rounded-md border-2 transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-blue-600',
          on ? 'border-blue-600 bg-blue-600 text-white' : 'border-slate-300 bg-white',
          hint && 'opacity-40',
        )}
      >
        {on && (
          <svg viewBox="0 0 24 24" className="size-4" fill="none" stroke="currentColor" strokeWidth={4} strokeLinecap="round" strokeLinejoin="round">
            <path d="M5 12.5l4.5 4.5L19 7.5" />
          </svg>
        )}
      </span>
    </span>
  )
}
