// What every control that sends a request to the appliance does (docs/design/interaction.md:
// Requests):
//
// - while the page can't reach the router, as the banner says, it is grayed out and does nothing,
//   with "Can't reach the router" as its tooltip and accessible description (`blocked`), so no
//   request is left waiting in the browser to act once the link is back;
// - once tapped, it shows that its request is pending, inside itself (a spinner, `aria-busy`), and
//   takes no other tap until the request is answered or has failed. The client gives every request
//   a time limit (api/client.ts), so it never waits longer than that.
//
// `useSend()` keeps both for a control, or a group of them, such as the action bar's buttons: only one
// of a group is pending at a time.
import { useRef, useState } from 'react'
import { UNREACHABLE_HINT, useUnreachable } from '../api/reach'

/** The props that gray out a control that does nothing now, for the reason `why`; none while it works. */
export function blocked(why: string | undefined) {
  return why ? { 'aria-disabled': true as const, title: why } : {}
}

export function useSend() {
  const unreachable = useUnreachable()
  const [pending, setPending] = useState<string | null>(null)
  // Set at once, so a second tap before the page draws again does nothing either.
  const busy = useRef(false)

  /**
   * Runs `act` for the control `key`, unless the router can't be reached or a request of the group is
   * pending. When it gives a promise, that is its request: the control is pending until it settles.
   */
  const send = (key: string, act: () => void | Promise<unknown>) => {
    if (unreachable || busy.current) return
    const request = act()
    if (!(request instanceof Promise)) return
    busy.current = true
    setPending(key)
    void request.finally(() => {
      busy.current = false
      setPending(null)
    })
  }

  return {
    /** The page can't reach the router: every control that sends is grayed out. */
    unreachable,
    /** Why a control that sends does nothing now, if it doesn't. */
    hint: unreachable ? UNREACHABLE_HINT : undefined,
    /** The key of the control whose request is pending, if any. */
    pending,
    send,
  }
}
