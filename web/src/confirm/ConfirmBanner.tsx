// The warning every signed-in page shows while a confirm window is open: a risky change was applied
// and reverts unless the client that made it confirms. It says when it reverts, by the appliance's
// clock as the clocks at home show it, and then which change, cut short to one line.
//
// Every change made while the window is open joins it and moves its deadline, so the banner follows
// the window live: it says how many changes revert together once there are several ("2 changes
// revert at …"), names them oldest first, the one that opened the window leading, and stays until
// the window closes, confirmed or reverted.
//
// Once the window closes, the banner says how it ended, in the same place, for about five seconds,
// and then fades out (ui/Lingering.tsx): "Confirmed: …" or, when the page heard the appliance revert
// it, "Reverted: …". A revert is a revision of its own, made by nobody, numbered right after the
// window's last; the appliance sends it before it says the window is gone, so the page knows it by
// the time the window closes. The pointer over it or keyboard focus on it keeps it; a tap dismisses
// it. Screen readers hear it as a status.
//
// It is a slim strip over the very top of the screen, over any open sheet's backdrop too, and takes
// no room in the page: nothing under it moves when it comes or goes. It fits above every tab's
// heading, so it covers nothing there. While the window is open it has nothing to tap, and taps go
// through it: the page that made the change confirms it by itself, and no other client can vouch
// for it.
import { useEffect, useRef, useState } from 'react'
import { useLive } from '../api/live'
import type { Schemas } from '../api/client'
import { Lingering } from '../ui/Lingering'

type Window = Schemas['ConfirmWindow']

/** How long the banner says how the window ended, in milliseconds. */
const ENDED_FOR = 5_000

const STRIP = 'pt-safe border-b text-sm'
const LINE = 'mx-auto block max-w-3xl truncate px-4 py-0.5'
const AMBER = 'border-amber-300 bg-amber-100 text-amber-950'
const GREEN = 'border-green-300 bg-green-100 text-green-950'

export function ConfirmBanner() {
  const windows = useLive('confirm_window')
  const open = windows?.[0]
  const revisions = useLive('revisions')
  // The window last seen open, and the one that closed while this page looked on.
  const seen = useRef<Window | undefined>(undefined)
  const [ended, setEnded] = useState<Window | null>(null)
  useEffect(() => {
    if (open) {
      seen.current = open
      setEnded(null)
    } else if (windows && seen.current) {
      setEnded(seen.current)
      seen.current = undefined
    }
  }, [open, windows])

  const reverted = ended && endedAs(ended, revisions) === 'reverted'
  // The status is always there, empty but for an outcome, so screen readers hear what comes into it.
  return (
    <>
      {open && <Open window={open} />}
      <div role="status" className="pointer-events-none fixed inset-x-0 top-0 z-50">
        {!open && ended && (
          <Lingering key={ended.id} shownFor={ENDED_FOR} onGone={() => setEnded(null)} className={`${STRIP} w-full ${reverted ? AMBER : GREEN}`}>
            <span className={LINE}>
              <span aria-hidden="true">{reverted ? '↩️ ' : '✅ '}</span>
              <span className="font-semibold">{reverted ? 'Reverted:' : 'Confirmed:'}</span> {summaries(ended.status.revisions)}
            </span>
          </Lingering>
        )}
      </div>
    </>
  )
}

/** The banner while the window is open. */
function Open({ window }: { window: Window }) {
  const { revisions, deadline } = window.status
  // The time of day on the wall at home, as the appliance wrote it: 2030-01-07T21:31:30-05:00.
  const at = deadline.slice(11, 19)
  const lead = revisions.length > 1 ? `${revisions.length} changes revert` : 'Reverts'
  return (
    <div role="alert" className={`${STRIP} pointer-events-none fixed inset-x-0 top-0 z-50 ${AMBER}`}>
      <p className={LINE}>
        <span aria-hidden="true">⚠️ </span>
        <span className="font-semibold">{lead} at {at} unless confirmed:</span> {summaries(revisions)}
      </p>
    </div>
  )
}

/**
 * How a window that closed ended, as far as this page heard: reverted when the revision right after
 * its last is the appliance's own (a revert, which nobody makes), else confirmed.
 */
function endedAs(window: Window, revisions: Schemas['Revision'][] | undefined): 'confirmed' | 'reverted' {
  const last = Number(window.status.revisions.at(-1)?.id ?? window.id)
  const revert = revisions?.find((r) => r.id === String(last + 1))
  return revert && !revert.status.made_by ? 'reverted' : 'confirmed'
}

const summaries = (revisions: Window['status']['revisions']) => revisions.map((r) => r.status.summary).join(', ')
