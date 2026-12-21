// The warning every signed-in page shows while a confirm window is open: a risky change was applied
// and reverts unless the client that made it confirms. It says when it reverts, by the appliance's
// clock as the clocks at home show it, and then which change, cut short to one line.
//
// Every change made while the window is open joins it and moves its deadline, so the banner follows
// the window live: it says how many changes revert together once there are several ("2 changes
// revert at …"), names them oldest first, the one that opened the window leading, and stays until
// the window closes, confirmed or reverted.
//
// Once the window closes confirmed, the banner says so, in the same place, for about five seconds,
// and then fades out (ui/Lingering.tsx): "Confirmed: …". The pointer over it or keyboard focus on it
// keeps it; a tap dismisses it. Screen readers hear it as a status. A window that reverted says
// nothing here: the revert notice says it instead, red, until someone taps OK (./RevertNotice.tsx),
// on every page, those that load later too. The page tells a revert by the revision right after the
// window's last, which nobody makes, or by a revert notice from after its last change; the appliance
// sends both before it says the window is gone. Each comes in a message of its own, so the banner
// gives way as soon as the page hears either, not once it hears that the window is gone: the banner
// and the revert notice never show together.
//
// It is a slim strip over the very top of the screen, over any open sheet's backdrop too, and takes
// no room in the page: nothing under it moves when it comes or goes. It fits above every tab's
// heading, so it covers nothing there. While the window is open it has nothing to tap, and taps go
// through it: the page that made the change confirms it by itself, and no other client can vouch
// for it.
//
// The same strip says when this page has lost the appliance: once its live socket has been down for
// two seconds (a shorter blip shows nothing), "Can't reach the router · reconnecting…", dark gray,
// with a spinner where the other notes have their sign, until the socket is back. Once it has been
// down for about 30 seconds the page may never get it back by itself, as after a reset, when the
// appliance has a new certificate (api/reach.ts): the strip says "Can't reach the router" and offers
// Reload, a text button at its end, the one thing on it that takes a tap. A link that went silent without closing the socket, as when a cable is pulled,
// is noticed once the appliance's heartbeat has been missing for five seconds (api/live.ts), and the
// strip says so at once then. While it lasts it wins over the confirm window's banner: what the page
// last heard of the window may be stale by then, and the page can't confirm anything meanwhile
// anyway. Once back, the page hears the window as it is now: its banner again, or how it ended.
// Otherwise the strip says "Connected again" for a few seconds, as a lingering note. While it says
// the page can't reach the router, every control that sends a request is grayed out (api/reach.ts).
//
// The app shows it wherever it follows the appliance live (App.tsx): in the daily view, and on first
// boot's pages, where a pulled cable matters as much.
//
// After Activate from a device on the router's own Wi-Fi, the setup Wi-Fi (#301), the page loses the
// router as the household Wi-Fi takes the setup Wi-Fi's place. While Activate's window is still open
// (it reverts to revision 0, the state setup left), the whole screen says what to do next, from
// Activate on until the page reaches the router again after losing it (./JoinScreen.tsx): join the
// household Wi-Fi, with its password to copy, and the time left before the box reverts, counted by
// the page's own clock as the overdue notice counts it (./OverdueNotice.tsx). Once that time is up,
// or for any other loss, the strip says what it says above. There is no confirm window before
// Activate, so there it only ever says whether the page reaches the appliance. It fits above the
// wizard's row of Back and the progress bars too, so it covers nothing there either.
import { useEffect, useRef, useState } from 'react'
import { useLive } from '../api/live'
import { useOnRouterWifi } from '../setup/onePort'
import type { Lost } from '../api/reach'
import type { Schemas } from '../api/client'
import { Lingering } from '../ui/Lingering'
import { Spinner } from '../ui/Spinner'
import { JoinScreen } from './JoinScreen'

type Window = Schemas['ConfirmWindow']

/** How long the banner says how the window ended, in milliseconds. */
const ENDED_FOR = 5_000
/** How long the banner says the page reaches the appliance again, in milliseconds. */
const BACK_FOR = 3_000

const STRIP = 'pt-safe border-b text-sm'
const LINE = 'mx-auto block max-w-3xl truncate px-4 py-0.5'
const AMBER = 'border-amber-300 bg-amber-100 text-amber-950'
const GREEN = 'border-green-300 bg-green-100 text-green-950'
/**
 * The page has lost the appliance: gray, as whatever the page can't tell is, but dark, so it stands
 * out from the page's own pale gray as a strip of its own rather than a header that came loose.
 */
const GRAY = 'border-slate-900 bg-slate-800 text-white'

/** The banner, with whether the page has lost the appliance (`useLost`, which the app works out once). */
export function ConfirmBanner({ reach }: { reach: Lost }) {
  const windows = useLive('confirm_window')
  const open = windows?.[0]
  const revisions = useLive('revisions')
  const notice = useLive('revert_notice')?.[0]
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

  const { lost, back, settled } = reach
  // The window's banner, or how it ended, says by itself that the page is back. Once drawn: the
  // state is the app's, and "Connected again" isn't drawn beside either meanwhile.
  const said = back && !!(open || ended)
  useEffect(() => void (said && settled()), [said, settled])

  const reverted = !!ended && endedAs(ended, revisions, notice) === 'reverted'
  // A window the page heard revert is over, though the word that it closed may still be on its way.
  const pending = open && endedAs(open, revisions, notice) === 'reverted' ? undefined : open
  const join = useJoinHousehold(pending, lost)
  // The status is always there, empty but for a note, so screen readers hear what comes into it.
  return (
    <>
      {pending && !lost && <Open window={pending} />}
      {join && <JoinScreen {...join} />}
      <div role="status" className="pointer-events-none fixed inset-x-0 top-0 z-50">
        {lost && !join && (
          <div className={`${STRIP} ${GRAY}`}>
            {reach.long ? (
              <p className="mx-auto flex max-w-3xl items-baseline justify-between gap-4 px-4 py-0.5">
                <span className="truncate font-semibold">Can't reach the router</span>{' '}
                <button type="button" onClick={() => location.reload()} className="pointer-events-auto shrink-0 font-semibold text-sky-300">
                  Reload
                </button>
              </p>
            ) : (
              <p className={LINE}>
                <Spinner className="mr-2 text-slate-400" />
                <span className="font-semibold">Can't reach the router</span> <span className="text-slate-300">· reconnecting…</span>
              </p>
            )}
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
        {!lost && !open && ended && !reverted && (
          <Lingering key={ended.id} shownFor={ENDED_FOR} onGone={() => setEnded(null)} className={`${STRIP} w-full ${GREEN}`}>
            <span className={LINE}>
              <span aria-hidden="true">✅ </span>
              <span className="font-semibold">Confirmed:</span> {summaries(ended.status.revisions)}
            </span>
          </Lingering>
        )}
      </div>
    </>
  )
}

/**
 * While Activate's window is open on a device on the router's own Wi-Fi (#301), from Activate on,
 * since the setup Wi-Fi it is on goes away, until the page reaches the router again after losing it:
 * the household Wi-Fi's name and password, and the time left before the box reverts, as "1:12".
 * Counted from when the page first heard the window's deadline; `undefined` once it is up, and at
 * any other time.
 */
function useJoinHousehold(open: Window | undefined, lost: boolean): { name: string; password: string; left: string } | undefined {
  const spec = useLive('wifi')?.[0]?.spec
  const name = spec?.name
  const onRouterWifi = useOnRouterWifi()
  const activating = open?.status.reverts_to === '0'
  const deadline = open?.status.deadline
  const latest = open?.status.revisions.at(-1)?.status.made_at
  // When the page first heard this deadline, by its own clock.
  const key = open ? `${open.id} ${deadline}` : undefined
  const [heard, setHeard] = useState<{ key?: string; at: number }>({ at: 0 })
  if (key !== heard.key) setHeard({ key, at: Date.now() })
  // The window in which the page lost the router: once it reaches it again, the phone is back.
  const [lostIn, setLostIn] = useState<string>()
  if (lost && key && key !== lostIn) setLostIn(key)
  const back = !lost && !!key && key === lostIn
  const [now, setNow] = useState(Date.now)
  const showing = activating && onRouterWifi && !!name && !back
  useEffect(() => {
    if (!showing) return
    setNow(Date.now())
    const t = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(t)
  }, [showing])
  if (!showing || !deadline || !latest) return undefined
  const seconds = Math.ceil((Date.parse(deadline) - Date.parse(latest) - (now - heard.at)) / 1000)
  if (seconds <= 0) return undefined
  return { name, password: spec?.password ?? '', left: `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}` }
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
 * its last is the appliance's own (a revert, which nobody makes), or when the revert notice is from
 * after its last change; else confirmed. For a window the page still has open, 'reverted' means the
 * page heard the revert before hearing that the window closed.
 */
function endedAs(window: Window, revisions: Schemas['Revision'][] | undefined, notice: Schemas['RevertNotice'] | undefined): 'confirmed' | 'reverted' {
  const latest = window.status.revisions.at(-1)
  const last = Number(latest?.id ?? window.id)
  const revert = revisions?.find((r) => r.id === String(last + 1))
  if (revert && !revert.status.made_by) return 'reverted'
  const noted = notice && latest && Date.parse(notice.status.reverted_at) >= Date.parse(latest.status.made_at)
  return noted ? 'reverted' : 'confirmed'
}

const summaries = (revisions: Window['status']['revisions']) => revisions.map((r) => r.status.summary).join(', ')
