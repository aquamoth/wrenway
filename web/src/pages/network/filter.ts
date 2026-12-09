// The network map's filter (`Filter` in tree.ts), held for the page so that the map and the funnel's
// sheet (Filters.tsx), which is drawn over everything by the sheet host, read the same one live. It
// starts at online devices only, and stays as the owner set it while the page is open, on another tab
// too; a reload starts it afresh.
import { useSyncExternalStore } from 'react'
import { ONLINE_ONLY, type Filter } from './tree'

let filter = ONLINE_ONLY
const listeners = new Set<() => void>()

/** Sets the map's filter. */
export function setFilter(next: Filter) {
  filter = next
  for (const listener of listeners) listener()
}

/** The map's filter, live. */
export function useFilter(): Filter {
  return useSyncExternalStore(subscribe, () => filter)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}
