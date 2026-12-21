// The box's system version and its upgrades (docs/design/upgrades.md), as `GET /api/v1/system/firmware`
// says them: the version it runs, whether it is on trial, what its other slot holds, and the upgrade
// files on the USB sticks plugged in. The HAL doesn't say when a stick comes or goes, so the page asks
// again every few seconds while it shows them; an answer that doesn't come keeps the last one.
import { useEffect, useState } from 'react'
import { api, type Schemas } from '../api/client'

export type Firmware = Schemas['FirmwareStatus']
export type UpgradeFile = Schemas['UpgradeFile']
export type FileRefusal = Schemas['FileRefusal']

/** How often the page asks for the firmware again, in milliseconds. */
export const FIRMWARE_EVERY = 3_000

/** What the router says of its firmware, kept current while shown; `undefined` until it has answered. */
export function useFirmware(): Firmware | undefined {
  const [firmware, setFirmware] = useState<Firmware>()
  useEffect(() => {
    let current = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const ask = () => {
      api.GET('/api/v1/system/firmware').then(
        ({ data }) => {
          if (current && data) setFirmware(data.status)
        },
        () => {},
      ).finally(() => {
        if (current) timer = setTimeout(ask, FIRMWARE_EVERY)
      })
    }
    ask()
    return () => {
      current = false
      clearTimeout(timer)
    }
  }, [])
  return firmware
}

/** Why the router doesn't take a file, after its name, in one line. */
export const REFUSED: Record<FileRefusal, string> = {
  unreadable: "isn't an upgrade file",
  not_signed: "isn't signed",
  another_platform: 'is for another router',
  another_profile: 'is for another build',
  another_layout: 'needs the card written again',
  older: 'is older than this version',
  running: 'is the version running',
}

/** Starts the upgrade from the upgrade file `file`: the router answers its job. */
export function upgrade(file: string) {
  return api.POST('/api/v1/system/firmware/upgrade', { body: { file } })
}
