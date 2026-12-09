// The pause button, grown from PauseToggle on prototype/daily-phone-ui (variant A). Its colour is the
// state, green while access runs and red while it is paused, and its label names what a tap does
// (Pause, Resume), so colour never carries the meaning alone. Nothing beside it repeats the state,
// and it keeps its size whatever it says, so nothing moves when the state changes
// (docs/design/interaction.md: state lives in the control). It shows the state the appliance has:
// a tap asks for the other one, and the button turns once the appliance has it, on every client.
// A tap the lockout rules rule out grays it out, keeping its colour faintly: it does nothing, and
// says why in its tooltip and accessible description. So it is while the page can't reach the
// router (ui/send.ts). Once tapped, a spinner in place of its icon says its request is pending.
import { cx } from './cx'
import { blocked, useSend } from './send'
import { Spinner } from './Spinner'

export function PauseButton({ paused, name, setPaused, ruledOut, wide = false }: {
  /** Whether the appliance has it paused. */
  paused: boolean
  /** What it pauses, for its accessible name: "Pause Home". */
  name: string
  /** Asks the appliance for it; resolves once it has answered. */
  setPaused: (paused: boolean) => Promise<unknown>
  /** Why a tap is ruled out, such as a pause of the device this page is on; `undefined` while it isn't. */
  ruledOut?: string
  /** Full width, under the head of a sheet; otherwise a pill, such as right of a name on a card. */
  wide?: boolean
}) {
  const { hint, pending, send } = useSend()
  const action = paused ? 'Resume' : 'Pause'
  const why = ruledOut ?? hint
  return (
    <button
      type="button"
      aria-label={`${action} ${name}`}
      {...blocked(why)}
      aria-busy={pending ? true : undefined}
      onClick={(e) => {
        if (!why) send('pause', () => setPaused(!paused))
        // A button blurs after a tap, so no focus ring lingers on one that stays on screen.
        e.currentTarget.blur()
      }}
      className={cx(
        'shrink-0 px-3 text-sm font-semibold text-white',
        paused ? 'bg-red-600' : 'bg-emerald-600',
        why ? 'cursor-not-allowed opacity-40' : paused ? 'active:bg-red-700' : 'active:bg-emerald-700',
        wide ? 'min-h-11 w-full rounded-xl' : 'min-h-10 w-28 rounded-full',
      )}
    >
      {pending ? <Spinner /> : <span aria-hidden="true">{paused ? '▶' : '⏸'}</span>} {action}
    </button>
  )
}
