// Why the appliance refused a change this page asked for, in the appliance's own words, as its
// refusal's `message` has them: a control that makes a change at once (a pause button, a group's
// choice, a sheet's action that leaves) has no room of its own for a sentence, so the words go over
// the screen, as the confirm window's banner does. It is a strip near the top of the screen, under
// the confirm window's banner, and takes no room: nothing under it moves when it comes or goes.
// Sheets rise from the bottom, so it sits over a sheet's backdrop rather than its controls (a
// sheet's Done, a group's choice), and a tap on it only dismisses it, never what is under it. There
// is one per page: it goes by itself after a few seconds, and the next refusal, from whichever
// control, takes its place. The control itself keeps the state the appliance has
// (docs/design/interaction.md: state lives in the control, and Refusal). A change the page can tell
// is ruled out, such as by the lockout rules (devices/lockout.ts), is never offered: its control is
// grayed out instead, so it never comes to a refusal.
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
  // Only the strip itself takes taps, and a tap on it only dismisses it: it is drawn outside every
  // sheet, so the tap never reaches a sheet's backdrop.
  return (
    <div role="alert" className="pt-safe pointer-events-none fixed inset-x-0 top-0 z-50 px-4">
      <p
        onClick={() => shown === refusal && show(null)}
        className="pointer-events-auto mx-auto mt-8 max-w-lg rounded-2xl border border-red-300 bg-red-50 px-4 py-3 text-sm text-red-950 shadow-lg"
      >
        {refusal.message}
      </p>
    </div>
  )
}
