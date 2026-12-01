// Installing onto the box's disk from the install stick (docs/design/first-boot.md: Install on this
// box): what the router says of itself (live, and the disks it may be installed onto), sending the
// install, and whether this page started one the router accepted. From then on the page shows only
// the install (system/InstallPage.tsx), in place of the daily view, until it is over: done once the
// stick is out and the router is back from its disk, or failed, when the router goes on live.
import { useEffect, useState, useSyncExternalStore } from 'react'
import { api, type Schemas } from '../api/client'

export type InstallDisk = Schemas['InstallDisk']

/** What `GET /api/v1/system` says: whether the box runs live, and the disks it may be installed onto. */
export type SystemNow = { live: boolean; disks: InstallDisk[] }

/** What the router says of itself, once it has answered; `undefined` until then. */
export function useSystem(): SystemNow | undefined {
  const [system, setSystem] = useState<SystemNow>()
  useEffect(() => {
    let current = true
    // Should the router not answer, nothing live is offered.
    api.GET('/api/v1/system').then(
      ({ data }) => {
        if (current && data) setSystem({ live: data.status.live, disks: data.status.disks })
      },
      () => {},
    )
    return () => {
      current = false
    }
  }, [])
  return system
}

/** Sends the install onto `disk`, as a form with the admin password. */
export async function install(disk: string, password: string) {
  const form = new FormData()
  form.append('disk', disk)
  form.append('password', password)
  return api.POST('/api/v1/system/install', { body: form as never, bodySerializer: (body: unknown) => body as FormData })
}

/** The install this page started, and the disk it erases. */
export type Installing = { job: string; disk: string }

let installing: Installing | null = null
const listeners = new Set<() => void>()

/** The router accepted this page's install, as job `job`, onto the disk named `disk`; or the install is over (`null`). */
export function setInstalling(value: Installing | null) {
  installing = value
  for (const listener of listeners) listener()
}

/** The install this page started, while it isn't over. */
export function useInstalling(): Installing | null {
  return useSyncExternalStore(subscribe, () => installing)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}
