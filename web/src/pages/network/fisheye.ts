// Whether the network map is drawn through the fisheye (#477), or flat. It is flat over floor plans,
// which the fisheye bends, and has the fisheye without them, until the owner chooses otherwise. Each
// browser keeps its own choice, and only one that isn't the usual; the router keeps none.
import { useSyncExternalStore } from 'react'
import type { FloorPlans } from './plans'

const KEY = 'wrenway.map'
const listeners = new Set<() => void>()

/** The browser's choice: `null` for the usual one. */
function read(): string | null {
  try {
    return localStorage.getItem(KEY)
  } catch {
    return null
  }
}

function subscribe(changed: () => void) {
  listeners.add(changed)
  window.addEventListener('storage', changed)
  return () => {
    listeners.delete(changed)
    window.removeEventListener('storage', changed)
  }
}

const usual = (floorPlans?: FloorPlans) => !floorPlans?.spec.plans.length

/** Whether the fisheye is on, live, for a map with these floor plans. */
export function useFisheye(floorPlans?: FloorPlans): boolean {
  const chosen = useSyncExternalStore(subscribe, read)
  return chosen === null ? usual(floorPlans) : chosen === 'fisheye'
}

export function setFisheye(on: boolean, floorPlans: FloorPlans) {
  try {
    if (on === usual(floorPlans)) localStorage.removeItem(KEY)
    else localStorage.setItem(KEY, on ? 'fisheye' : 'flat')
  } catch {
    // A browser that keeps nothing has the usual one.
  }
  listeners.forEach((changed) => changed())
}
