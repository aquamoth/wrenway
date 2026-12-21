// What the page expects once a confirm window's deadline has passed while it can't reach the router:
// nobody could confirm the change from here, so the router reverts it, or has (#132, the owner's
// call). The page says so at once, in the notification bar, where the revert notice goes: "Not
// confirmed within 90 seconds. The router reverts the change." It is orange, not red: it is what the
// page expects, not what the router said (docs/design/interaction.md: Colour). It has no OK, and
// stays until the page reaches the router again. Then the router's own revert notice takes its place
// (./RevertNotice.tsx), or, should some other page have confirmed the change, it simply goes.
//
// The router can't tell the page its deadline then, so the page works it out by its own clock: the
// page counts the time from the window's latest change to its deadline, starting when it
// first heard the window with that deadline. A page that heard it late (it loaded while the window
// was open) expects the revert late, never early.
import { createPortal } from 'react-dom'
import { useEffect, useState } from 'react'
import { useLive } from '../api/live'
import { useUnreachable } from '../api/reach'
import { useStickySlot } from '../ui/Refusal'
import { within } from './confirm'

/** The confirmation period in seconds, available once the deadline passes by this page’s clock. */
function useOverdue(): number | undefined {
  const open = useLive('confirm_window')?.[0]
  const latest = open?.status.revisions.at(-1)?.status.made_at
  const deadline = open?.status.deadline
  // The window and its deadline: a change that joins the window moves it.
  const key = open ? `${open.id} ${deadline}` : undefined
  const [overdue, setOverdue] = useState<string | undefined>(undefined)
  useEffect(() => {
    if (!key || !deadline || !latest) return
    const t = setTimeout(() => setOverdue(key), Math.max(0, Date.parse(deadline) - Date.parse(latest)))
    return () => clearTimeout(t)
  }, [key, deadline, latest])
  return key && overdue === key ? open?.status.confirm_seconds : undefined
}

export function OverdueNotice() {
  const seconds = useOverdue()
  const lost = useUnreachable()
  const slot = useStickySlot()
  if (!slot || !lost || seconds === undefined) return null
  return createPortal(
    <div role="alert" className="pointer-events-auto rounded-2xl border border-amber-300 bg-amber-100 px-4 py-3 text-sm text-amber-950 shadow-lg">
      <span className="font-semibold">Not confirmed within {within(seconds)}.</span> The router reverts the change.
    </div>,
    slot,
  )
}
