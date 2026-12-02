// The revert notice: the router reverted a change because nobody confirmed it in time, and every page
// that follows the router says so until someone taps OK (docs/design/interaction.md: Revert notice).
// The router keeps it (`revert_notice`, a live topic), across its restarts too, so a page that loads
// or reconnects after the revert shows it as well as one that watched it happen: "Reverted: Rolled
// back to revision 3. It wasn't confirmed within 90 seconds."
//
// It is red and sticky: it never fades, and needs no hover to stay. OK dismisses it for the router,
// so every page drops it, and it doesn't come back on a reload. OK is a request like any other
// (ui/send.ts): grayed out while the page can't reach the router, with a spinner while it is pending.
//
// It sits in the notification bar (ui/Refusal.tsx), above any refusal, under the banner.
import { createPortal } from 'react-dom'
import { api } from '../api/client'
import { useLive } from '../api/live'
import { refuse, useStickySlot } from '../ui/Refusal'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

/** How long a change may wait to be confirmed before it reverts (`CONFIRM_WITHIN` in the core). */
const CONFIRM_WITHIN_SECONDS = 90

export function RevertNotice() {
  const notice = useLive('revert_notice')?.[0]
  const slot = useStickySlot()
  const { send, pending, hint } = useSend()
  if (!notice || !slot) return null

  const dismiss = () =>
    send('ok', async () => {
      const { error } = await api.DELETE('/api/v1/changesets/reverted')
      if (error) refuse(error.message)
    })
  return createPortal(
    <div role="alert" className="pointer-events-auto flex items-center gap-3 rounded-2xl bg-red-700 py-2 pr-2 pl-4 text-sm text-white shadow-lg">
      <p className="min-w-0 flex-1">
        <span className="font-semibold">Reverted:</span> {notice.status.summary}. It wasn't confirmed within {CONFIRM_WITHIN_SECONDS} seconds.
      </p>
      <button
        type="button"
        onClick={dismiss}
        {...blocked(hint)}
        aria-busy={pending === 'ok' || undefined}
        className={cx('flex min-h-11 shrink-0 items-center rounded-xl px-4 font-semibold text-white', hint ? 'cursor-not-allowed opacity-40' : 'active:bg-white/15')}
      >
        OK
        {pending === 'ok' && <Spinner className="ml-2" />}
      </button>
    </div>,
    slot,
  )
}
