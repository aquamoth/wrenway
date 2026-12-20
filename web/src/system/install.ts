// Installing onto the box's disk from the install stick (docs/design/first-boot.md: Install on this
// box): what the router says of itself (live, and the disks it may be installed onto), sending the
// install, and whether this page started one the router accepted. From then on the page shows only
// the install (system/InstallPage.tsx), in place of the daily view or the wizard, until it is over:
// done once the stick is out and the router is back from its disk, or failed, when the router goes on
// live.
import { useEffect, useState, useSyncExternalStore } from 'react'
import { api, FILE_REQUEST, type Schemas } from '../api/client'
import type { RestoreRequest } from './configuration'

export type InstallDisk = Schemas['InstallDisk']
export type CardProblem = Schemas['CardProblem']

/**
 * What `GET /api/v1/system` says: whether the box runs live, the disks it may be installed onto, and
 * why the card it runs from couldn't take its layout (a Raspberry Pi's, which never runs live).
 */
export type SystemNow = { live: boolean; disks: InstallDisk[]; card?: CardProblem | null }

/** What the router says of itself, once it has answered; `undefined` until then. */
export function useSystem(): SystemNow | undefined {
  const [system, setSystem] = useState<SystemNow>()
  useEffect(() => {
    let current = true
    // Should the router not answer, nothing live is offered.
    const none = () => current && setSystem({ live: false, disks: [] })
    api.GET('/api/v1/system').then(({ data }) => {
      if (!current) return
      if (data) setSystem({ live: data.status.live, disks: data.status.disks, card: data.status.card })
      else none()
    }, none)
    return () => {
      current = false
    }
  }, [])
  return system
}

/**
 * Sends the install onto `disk`, as a form: with the admin password once it exists, or with a
 * configuration file `brought`, to start the installed router from, and the passwords that open it,
 * as a restore takes them.
 */
export async function install(disk: string, password: string, brought?: RestoreRequest) {
  const form = new FormData()
  form.append('disk', disk)
  if (brought) {
    form.append('file', brought.file)
    form.append('password', brought.password)
    if (brought.filePassword) form.append('file_password', brought.filePassword)
    if (brought.anotherBox) form.append('another_box', 'true')
  } else {
    form.append('password', password)
  }
  // It may bring a configuration file, which the router opens before it answers.
  return api.POST('/api/v1/system/install', { body: form as never, bodySerializer: (body: unknown) => body as FormData, ...FILE_REQUEST })
}

export function upgrade(disk: string, password: string) {
  return api.POST('/api/v1/system/upgrade', { body: { disk, password } })
}

/**
 * The install this page started, the selected disk, and, when it brought a configuration file, the
 * password that opened it: the installed router's admin password, which the page signs in with once
 * the router is back from its disk.
 */
export type Installing = { upgrading?: boolean; job: string; disk: string; signIn?: string }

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
