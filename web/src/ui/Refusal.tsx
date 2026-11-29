// Why the appliance refused a change this page asked for, in the appliance's own words, as its
// refusal's `message` has them: a control that makes a change at once (a pause button, a group's
// choice, a sheet's action that leaves) has no room of its own for a sentence, so the words go over
// the screen, as the confirm window's banner does. It is a strip over the bottom of the screen, over
// any open sheet too, and takes no room: nothing under it moves when it comes or goes, and taps go
// through it. There is one per page: it goes by itself after a few seconds, and the next refusal,
// from whichever control, takes its place. The control itself keeps the state the appliance has
// (docs/design/interaction.md: state lives in the control, and Refusal).
//
// `refuse(message)` shows one; `<RefusalNote />` is drawn once, by the app.
import { useEffect, useSyncExternalStore } from 'react'

/** How long a refusal stays on screen, in milliseconds. */
const SHOWN_FOR = 6_000

/** The refusal on screen, numbered, so that each one is shown for its own few seconds. */
type Shown = { message: string; n: number }

let shown: Shown | null = null
const listeners = new Set<() => void>()

function show(next: Shown | null) {
  shown = next
  for (const listener of listeners) listener()
}

/** Shows why the appliance refused a change, in its own words, in place of any refusal on screen. */
export function refuse(message: string) {
  show({ message, n: (shown?.n ?? 0) + 1 })
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

export function RefusalNote() {
  const refusal = useSyncExternalStore(subscribe, () => shown)
  useEffect(() => {
    if (!refusal) return
    const gone = setTimeout(() => shown === refusal && show(null), SHOWN_FOR)
    return () => clearTimeout(gone)
  }, [refusal])
  if (!refusal) return null
  return (
    <div role="alert" className="pb-safe pointer-events-none fixed inset-x-0 bottom-0 z-50 px-4">
      <p className="mx-auto mb-4 max-w-lg rounded-2xl border border-red-300 bg-red-50 px-4 py-3 text-sm text-red-950 shadow-lg">{refusal.message}</p>
    </div>
  )
}
