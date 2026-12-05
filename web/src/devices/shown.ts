// What the web UI shows of what the appliance lists (#166). Anything heard online shows, whatever
// happened to it before (a Forget, a move). Something nobody placed or trusted that is offline is
// hidden: a device in Untrusted, or a switch or an access point in Untrusted that nobody trusted.
// One in any other group shows offline too, the Black hole's included: the Black hole is a group
// like any other.
//
// Hidden, not dropped: the appliance still lists it, with everything about it, so a sheet open on it
// stays, History names it and Roll back reaches it, and it shows again, as it was, once it is online.
// Every list of devices or of switches and access points goes through it: the Network tab's scheme,
// the Devices tab, Home's cards, the Family tab's counts, a group's sheet, and first boot's Devices
// step and its switches and access points step. A sheet reads its item by id, from everything the
// appliance lists.
import { useMemo } from 'react'
import type { Device, Infrastructure } from '../api/client'
import { useLive } from '../api/live'

/** Whether the web UI shows a device, a switch or an access point: online, placed in a group other than Untrusted, or trusted. */
export function isShown(thing: Device | Infrastructure): boolean {
  const trusted = 'trusted' in thing.spec && thing.spec.trusted === true
  return thing.status.online || thing.spec.group !== 'untrusted' || trusted
}

/** The devices the web UI shows, live (`isShown`); `undefined` until the appliance has said. */
export function useShownDevices(): Device[] | undefined {
  const devices = useLive('devices')
  return useMemo(() => devices?.filter(isShown), [devices])
}
