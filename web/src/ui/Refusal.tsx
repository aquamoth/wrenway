// Why the appliance refused a change this page asked for, in the appliance's own words, as its
// refusal's `message` has them: a control that makes a change at once (a pause button, a group's
// choice, a sheet's action that leaves) has no room of its own for a sentence, so the words go over
// the screen, as the confirm window's banner does. It is a strip near the top of the screen, under
// the confirm window's banner, and takes no room: nothing under it moves when it comes or goes.
// Sheets rise from the bottom, so it sits over a sheet's backdrop rather than its controls (a
// sheet's Done, a group's choice), and a tap on it only dismisses it, never what is under it. There
// is one per page: it fades out by itself after six seconds, which stop while the pointer is over it
// or it has keyboard focus (ui/Lingering.tsx), and the next refusal, from whichever control, takes
// its place. The control itself keeps the state the appliance has (docs/design/interaction.md: state
// lives in the control, and Refusal). A change the page can tell is ruled out, such as by the lockout
// rules (devices/lockout.ts), is never offered: its control is grayed out instead, so it never comes
// to a refusal.
//
// A request that didn't get through in time (api/client.ts) shows here too, in the client's words:
// "Couldn't reach the router. Try again."
//
// `refuse(message)` shows one; `<RefusalNote />` is drawn once, by the app.
import { useSyncExternalStore } from 'react'
import { isUnreachable, UNREACHABLE } from '../api/client'
import { Lingering } from './Lingering'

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

/**
 * Shows "Couldn't reach the router. Try again." when `error` says the request didn't get through in
 * time (api/client.ts), and says whether it did. A control that keeps the appliance's refusals in a
 * place of its own, such as a field outlined red, still says this one here: it is not about the value.
 */
export function refuseUnreachable(error: unknown): boolean {
  if (isUnreachable(error)) refuse(UNREACHABLE.message)
  return isUnreachable(error)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

export function RefusalNote() {
  const refusal = useSyncExternalStore(subscribe, () => shown)
  if (!refusal) return null
  // Only the strip itself takes taps, and a tap on it only dismisses it: it is drawn outside every
  // sheet, so the tap never reaches a sheet's backdrop.
  return (
    <div role="alert" className="pt-safe pointer-events-none fixed inset-x-0 top-0 z-50 px-4">
      <Lingering
        key={refusal.n}
        shownFor={SHOWN_FOR}
        onGone={() => shown === refusal && show(null)}
        className="mx-auto mt-8 w-full max-w-lg rounded-2xl border border-red-300 bg-red-50 px-4 py-3 text-sm text-red-950 shadow-lg"
      >
        {refusal.message}
      </Lingering>
    </div>
  )
}
