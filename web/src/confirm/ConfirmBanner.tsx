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
//
// The same strip says when this page has lost the appliance: once its live socket has been down for
// two seconds (a shorter blip shows nothing), "Can't reach the router · reconnecting…", gray, until
// the socket is back. A link that went silent without closing the socket, as when a cable is pulled,
// is noticed once the appliance's heartbeat has been missing for five seconds (api/live.ts), and the
// strip says so at once then. While it lasts it wins over the confirm window's banner: what the page
// last heard of the window may be stale by then, and the page can't confirm anything meanwhile
// anyway. Once back, the page hears the window as it is now: its banner again, or how it ended.
// Otherwise the strip says "Connected again" for a few seconds, as a lingering note.
//
// The app shows it wherever it follows the appliance live (App.tsx): in the daily view, and on first
// boot's pages, where a pulled cable matters as much. There is no confirm window before Activate, so
// there it only ever says whether the page reaches the appliance. It fits above the wizard's row of
// Back and the progress bars too, so it covers nothing there either.
import { useEffect, useRef, useState } from 'react'
import { lostSince, useLive, useReachable } from '../api/live'
import type { Schemas } from '../api/client'
import { Lingering } from '../ui/Lingering'

type Window = Schemas['ConfirmWindow']

/** How long the banner says how the window ended, in milliseconds. */
const ENDED_FOR = 5_000
/** How long the page misses the appliance before the banner says so, in milliseconds. */
const LOST_AFTER = 2_000
/** How long the banner says the page reaches the appliance again, in milliseconds. */
const BACK_FOR = 3_000

const STRIP = 'pt-safe border-b text-sm'
const LINE = 'mx-auto block max-w-3xl truncate px-4 py-0.5'
const AMBER = 'border-amber-300 bg-amber-100 text-amber-950'
const GREEN = 'border-green-300 bg-green-100 text-green-950'
const GRAY = 'border-slate-300 bg-slate-100 text-slate-900'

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

  const { lost, back, settled } = useLost()
  // The window's banner, or how it ended, says by itself that the page is back.
  if (back && (open || ended)) settled()

  const reverted = ended && endedAs(ended, revisions) === 'reverted'
  // The status is always there, empty but for a note, so screen readers hear what comes into it.
  return (
    <>
      {open && !lost && <Open window={open} />}
      <div role="status" className="pointer-events-none fixed inset-x-0 top-0 z-50">
        {lost && (
          <div className={`${STRIP} ${GRAY}`}>
            <p className={LINE}>
              <span aria-hidden="true">🔌 </span>
              <span className="font-semibold">Can't reach the router</span> · reconnecting…
            </p>
          </div>
        )}
        {!lost && back && !open && !ended && (
          <Lingering shownFor={BACK_FOR} onGone={settled} className={`${STRIP} w-full ${GREEN}`}>
            <span className={LINE}>
              <span aria-hidden="true">✅ </span>
              <span className="font-semibold">Connected again</span>
            </span>
          </Lingering>
        )}
        {!lost && !open && ended && (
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

/**
 * Whether the page has missed the appliance for `LOST_AFTER` (`lost`), and whether it reaches it
 * again since (`back`), until `settled` is called.
 */
function useLost() {
  const reachable = useReachable()
  const [lost, setLost] = useState(false)
  const [back, setBack] = useState(false)
  const [shown] = useState(Date.now)
  useEffect(() => {
    if (reachable) return
    // Counted from when the page last heard the appliance: a link that went silent was noticed only
    // after a few seconds, which already count. Never from before the banner was there to say so.
    const missed = Date.now() - Math.max(lostSince(), shown)
    const t = setTimeout(() => setLost(true), Math.max(0, LOST_AFTER - missed))
    return () => clearTimeout(t)
  }, [reachable, shown])
  // Back: set as the page renders, so the strip never says "lost" once the socket is open.
  if (reachable && lost) {
    setLost(false)
    setBack(true)
  }
  return { lost, back, settled: () => setBack(false) }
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
