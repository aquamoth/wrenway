// The web UI confirms a risky change by itself (docs/design/rest-api.md): a risky change, such as a
// rollback, is applied at once and reverts in 90 seconds unless a client confirms it from the
// appliance as it is now. Nobody taps anything.
//
// Any signed-in page will do, whichever device made the change: what the window guards against is an
// appliance nobody can manage any more, so it is enough that some device still reaches the
// appliance's management. While a window is open, every signed-in page of the daily view opens a
// new connection of its own (`probe`); one that gets through proves this device reaches the
// appliance under the new state, and the page confirms the window, by its id. A page the change cut
// off can't get through, so it confirms nothing and tries again every few seconds; with no page
// getting through, the change reverts. A change that joins the window moves its deadline, and every
// page proves it again, so a confirm never keeps a change no new connection has come through since.
// The first confirm closes the window; the others are too late, which is fine, and say nothing.
//
// A confirm that doesn't get through, or isn't answered in time (api/client.ts), is tried again in a
// few seconds, proved afresh, for as long as the page still sees the window open: one lost request
// must not let a change revert that this page could have confirmed.
import { useEffect } from 'react'
import { api, isUnreachable } from '../api/client'
import { probe, useLive } from '../api/live'
import { SILENT, write } from '../api/write'

/** How long a page that couldn't get through, or whose confirm didn't, waits before it tries again. */
const RETRY_AFTER = 2000

/** On every signed-in page: confirms the open confirm window once this browser gets through to the appliance. */
export function ConfirmWhenReached() {
  const windows = useLive('confirm_window')
  const open = windows?.[0]
  // A join moves the deadline: then the window is proved again.
  const id = open?.id
  const deadline = open?.status.deadline
  useEffect(() => {
    if (!id) return
    let stopped = false
    void (async () => {
      while (!stopped) {
        const fresh = await probe('confirm_window')
        if (stopped) return
        if (fresh) {
          // Closed meanwhile, or another window: nothing for this page to confirm.
          if (!fresh.some((w) => w.id === id)) return
          // No control waits for it: a refusal (too late, another page was first) says nothing.
          const { refusal } = await write(api.POST('/api/v1/changesets/pending/confirm', { body: { id } }), SILENT)
          if (!refusal || (!isUnreachable(refusal) && refusal.code !== 'wifi_applying')) return
        }
        await new Promise((resolve) => setTimeout(resolve, RETRY_AFTER))
      }
    })()
    return () => {
      stopped = true
    }
  }, [id, deadline])
  return null
}
