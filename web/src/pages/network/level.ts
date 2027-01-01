// Which level of the home's floor plans is looked at (#519): one for the map, its arranging and the Wi-Fi's
// coverage, held for the page as the filter is (filter.ts), so another tab doesn't lose it. 0 is the ground
// floor, where every page begins.
import { useSyncExternalStore } from 'react'

/** What a map that shows everything keeps free at the top for the picker, LevelPicker.tsx. */
export const PICKER_ROOM = 56

let level = 0
const listeners = new Set<() => void>()

export function setLevel(to: number) {
  level = to
  for (const listener of listeners) listener()
}

/** The level last chosen, live. There may be no plan on it. */
export const useLevel = () => useSyncExternalStore(subscribe, () => level)

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}
