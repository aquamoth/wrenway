// Whether this page started a factory reset, which the appliance accepted: from then on the box
// erases everything and powers off, so the page shows only that (system/ShutDownPage.tsx), in place
// of everything else (App.tsx). Nothing brings it back but a reload, by which time the router is
// gone or back at first boot.
import { useSyncExternalStore } from 'react'

let down = false
const listeners = new Set<() => void>()

/** The appliance accepted this page's factory reset. */
export function shutDown() {
  down = true
  for (const listener of listeners) listener()
}

/** Whether this page started a factory reset that the appliance accepted. */
export function useShutDown(): boolean {
  return useSyncExternalStore(subscribe, () => down)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}
