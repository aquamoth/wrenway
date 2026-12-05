// Following a cable (#172): on the Network tab, the name of what is at the other end of a port, in a
// hub's port panel or a device's "Connected to" row, is a link. Tapping it moves the map's focus there
// and switches the sheet to it; a hub opens on the port the cable arrives on. Elsewhere (the Devices
// tab, first boot) there is no map to follow it on, so the name is plain.
import type { ReactNode } from 'react'

/** Where a cable leads: a device, or an item of infrastructure and the port it arrives on, where the router can tell. */
export type Target = { kind: 'device'; id: string } | { kind: 'item'; id: string; port?: number }

/** Follows a cable to its other end: the map's focus and the sheet move there. */
export type Follow = (to: Target) => void

/** A name that follows the cable to what it names, where the sheet can; else the name alone. */
export function Go({ to, follow, children }: { to: Target; follow?: Follow; children: ReactNode }) {
  if (!follow) return <>{children}</>
  return (
    <button type="button" onClick={() => follow(to)} className="font-semibold text-blue-600 underline decoration-blue-300 underline-offset-2">
      {children}
    </button>
  )
}
