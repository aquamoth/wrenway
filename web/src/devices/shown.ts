import { useMemo } from 'react'
import type { Device, Infrastructure } from '../api/client'
import { useLive } from '../api/live'

/** Hidden items stay available by id for open sheets. */
export function isShown(thing: Device | Infrastructure): boolean {
  return thing.status.shown
}

/** The devices the web UI shows, live (`isShown`); `undefined` until the appliance has said. */
export function useShownDevices(): Device[] | undefined {
  const devices = useLive('devices')
  return useMemo(() => devices?.filter(isShown), [devices])
}
