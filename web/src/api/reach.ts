// Whether the page has lost the appliance, as the banner says it (confirm/ConfirmBanner.tsx): once its
// live socket has been down for `LOST_AFTER` (a shorter blip counts for nothing), until it is back.
// Once it has been down for `RELOAD_AFTER`, the page may never get it back by itself: after a reset or
// a reinstall the appliance has a new certificate, which a socket opened from this page fails on,
// silently to the page. Reloading shows the browser's certificate warning, which explains it, so the
// banner offers to reload then.
//
// The app works it out once, where it shows the banner (App.tsx), and hands it down as
// `Unreachable`: while it lasts, every control that sends a request is grayed out and does nothing
// (ui/send.ts), so nothing is left waiting in the browser to act once the link is back. Reading and
// moving about what the page already has still works. A page without the banner, such as the
// sign-in page, follows nothing live, and is never `Unreachable`.
import { createContext, useCallback, useContext, useEffect, useState } from 'react'
import { lostSince, useReachable } from './live'

/** How long the page misses the appliance before it counts as lost, in milliseconds. */
const LOST_AFTER = 2_000

/** How long the page misses the appliance before the banner offers to reload it, in milliseconds. */
const RELOAD_AFTER = 30_000

/** Why a control that sends a request does nothing now: its tooltip and accessible description. */
export const UNREACHABLE_HINT = "Can't reach the router"

/** Whether the page has lost the appliance, as the banner says it. */
export const Unreachable = createContext(false)

/** Whether the page has lost the appliance now, as the banner says it. */
export function useUnreachable(): boolean {
  return useContext(Unreachable)
}

/**
 * Whether the page has missed the appliance for `LOST_AFTER` (`lost`), and for `RELOAD_AFTER`
 * (`long`), and whether it reaches it again since (`back`), until `settled` is called.
 */
export function useLost() {
  const reachable = useReachable()
  const [lost, setLost] = useState(false)
  const [long, setLong] = useState(false)
  const [back, setBack] = useState(false)
  const [shown] = useState(Date.now)
  useEffect(() => {
    if (reachable) return
    // Counted from when the page last heard the appliance: a link that went silent was noticed only
    // after a few seconds, which already count. Never from before the banner was there to say so.
    const missed = Date.now() - Math.max(lostSince(), shown)
    const t = setTimeout(() => setLost(true), Math.max(0, LOST_AFTER - missed))
    const u = setTimeout(() => setLong(true), Math.max(0, RELOAD_AFTER - missed))
    return () => {
      clearTimeout(t)
      clearTimeout(u)
    }
  }, [reachable, shown])
  // Back: set as the page renders, so the strip never says "lost" once the socket is open.
  if (reachable && lost) {
    setLost(false)
    setLong(false)
    setBack(true)
  }
  const settled = useCallback(() => setBack(false), [])
  return { lost, long: lost && long, back, settled }
}

export type Lost = ReturnType<typeof useLost>
