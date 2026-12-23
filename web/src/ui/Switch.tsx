// A switch that turns something on or off at a tap: it shows what it is, so nothing beside it says
// "On" or "Off". Only the switch itself takes the tap, never its row or its label (#364): someone who
// reads with the pointer would turn things off while poking around. Its target is taller than it
// looks, for a thumb.
//
// The thumb is where the owner put it (`on`) and the track the colour of what it controls has now
// (`has`, the same unless given), so a change under way shows as a thumb at one end of a track still
// of the other's colour, and nothing around it moves.
import { cx } from './cx'
import { blocked } from './send'

export function Switch({ label, on, has = on, hint, busy = false, onChange }: {
  /** Names it for a screen reader. */
  label: string
  on: boolean
  has?: boolean
  /** Why a tap is ruled out, if it is: it is grayed out. */
  hint?: string
  /** Its request is pending: it takes no other tap. */
  busy?: boolean
  onChange: (on: boolean) => void
}) {
  return (
    <span className={cx('relative h-7 w-12 shrink-0', hint && 'opacity-40')}>
      <input
        type="checkbox"
        role="switch"
        aria-label={label}
        checked={on}
        {...blocked(hint)}
        disabled={!!hint || busy}
        onChange={() => onChange(!on)}
        className="peer absolute inset-x-0 -inset-y-2 z-10 h-11 w-full cursor-pointer appearance-none opacity-0 disabled:cursor-not-allowed"
      />
      <span
        aria-hidden="true"
        data-switch-has={has ? 'on' : 'off'}
        className={cx(
          'absolute inset-0 rounded-full transition-colors peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-blue-600 after:absolute after:top-0.5 after:left-0.5 after:size-6 after:rounded-full after:bg-white after:shadow after:transition-transform peer-checked:after:translate-x-5',
          has ? 'bg-blue-600' : 'bg-slate-300',
        )}
      />
    </span>
  )
}
