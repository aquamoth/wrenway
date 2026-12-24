// The owner's draft while they arrange the network map (#419), held for the page as the filter is
// (filter.ts), so another tab doesn't lose it. `undefined` while nobody arranges.
import { useSyncExternalStore } from 'react'
import type { FloorPlans } from './plans'

let draft: FloorPlans | undefined
const listeners = new Set<() => void>()

/** Changes the draft, from what it is now; to `undefined` when the arranging is over. */
export function arrange(change: (draft: FloorPlans | undefined) => FloorPlans | undefined) {
  draft = change(draft)
  for (const listener of listeners) listener()
}

/** The draft, live. */
export function useDraft(): FloorPlans | undefined {
  return useSyncExternalStore(subscribe, () => draft)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}
