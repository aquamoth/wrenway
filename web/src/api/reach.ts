// Whether the page has lost the appliance, as the banner says it (confirm/ConfirmBanner.tsx): once its
// live socket has been down for `LOST_AFTER` (a shorter blip counts for nothing), until it is back.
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

/** Why a control that sends a request does nothing now: its tooltip and accessible description. */
export const UNREACHABLE_HINT = "Can't reach the router"

/** Whether the page has lost the appliance, as the banner says it. */
export const Unreachable = createContext(false)

/** Whether the page has lost the appliance now, as the banner says it. */
export function useUnreachable(): boolean {
  return useContext(Unreachable)
}

/**
 * Whether the page has missed the appliance for `LOST_AFTER` (`lost`), and whether it reaches it
 * again since (`back`), until `settled` is called.
 */
export function useLost() {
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
  const settled = useCallback(() => setBack(false), [])
  return { lost, back, settled }
}

export type Lost = ReturnType<typeof useLost>
