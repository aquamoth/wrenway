// The warning every signed-in page shows while a confirm window is open: a risky change was applied
// and reverts unless the client that made it confirms. It says when it reverts, by the appliance's
// clock as the clocks at home show it, and then which change, cut short to one line.
//
// Every change made while the window is open joins it and moves its deadline, so the banner follows
// the window live: it says how many changes revert together once there are several ("2 changes
// revert at …"), names them oldest first, the one that opened the window leading, and stays until
// the window closes, confirmed or reverted.
//
// It is a slim strip over the very top of the screen, over any open sheet's backdrop too, and takes
// no room in the page: nothing under it moves when it comes or goes. It fits above every tab's
// heading, so it covers nothing there. It has nothing to tap, and taps go through it: the page that
// made the change confirms it by itself, and no other client can vouch for it.
import { useLive } from '../api/live'

export function ConfirmBanner() {
  const open = useLive('confirm_window')?.[0]
  if (!open) return null
  const { revisions, deadline } = open.status
  // The time of day on the wall at home, as the appliance wrote it: 2030-01-07T21:31:30-05:00.
  const at = deadline.slice(11, 19)
  const lead = revisions.length > 1 ? `${revisions.length} changes revert` : 'Reverts'
  return (
    <div role="alert" className="pt-safe pointer-events-none fixed inset-x-0 top-0 z-50 border-b border-amber-300 bg-amber-100 text-sm text-amber-950">
      <p className="mx-auto max-w-3xl truncate px-4 py-0.5">
        <span aria-hidden="true">⚠️ </span>
        <span className="font-semibold">{lead} at {at} unless confirmed:</span> {revisions.map((r) => r.status.summary).join(', ')}
      </p>
    </div>
  )
}
