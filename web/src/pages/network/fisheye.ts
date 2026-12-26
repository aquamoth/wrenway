// Whether the network map is drawn through the fisheye (#477), or flat. Each browser keeps its own
// choice; the router keeps none.
import { useSyncExternalStore } from 'react'

const KEY = 'wrenway.fisheye'
const listeners = new Set<() => void>()

function read(): boolean {
  try {
    return localStorage.getItem(KEY) !== 'off'
  } catch {
    return true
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

/** Whether the fisheye is on, live: it is until the owner turns it off. */
export function useFisheye(): boolean {
  return useSyncExternalStore(subscribe, read)
}

export function setFisheye(on: boolean) {
  try {
    localStorage.setItem(KEY, on ? 'on' : 'off')
  } catch {
    // A browser that keeps nothing has the fisheye on.
  }
  listeners.forEach((changed) => changed())
}
