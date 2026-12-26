// The box's system version and its upgrades (docs/design/upgrades.md), as `GET /api/v1/system/firmware`
// says them: which releases it follows and whether and when it updates itself, the version it runs, whether it is
// on trial, what its other slot holds, the newest release, and the upgrade files on the USB sticks
// plugged in. The HAL doesn't say when a stick comes or goes, so the page asks again every few seconds
// while it shows them; an answer that doesn't come keeps the last one.
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, type Schemas } from '../api/client'
import { useReachable } from '../api/live'
import { SILENT, write } from '../api/write'

export type Firmware = Schemas['FirmwareStatus']
/** What is set for it; the router leaves `time` out while it is `NIGHT`. */
export type FirmwareSpec = Required<Omit<Schemas['FirmwareSpec'], 'time'>> & Pick<Schemas['FirmwareSpec'], 'time'>
export type Ring = Schemas['Ring']
export type UpgradeFile = Schemas['UpgradeFile']
export type FileRefusal = Schemas['FileRefusal']

/** The time of day the router updates itself, until the owner chooses another. */
export const NIGHT = '03:00'

/** How often the page asks for the firmware again, in milliseconds. */
export const FIRMWARE_EVERY = 3_000

/** How often the router looks for a new release again while it can't, in milliseconds. */
const LOOK_AGAIN = 60_000

type Told = { status: Firmware; spec: FirmwareSpec }

/**
 * What the router says of its firmware, kept current while shown (`undefined` until it has answered),
 * what is set for it, and `save`, which changes that; it resolves `false` when the router refused. With
 * `looks`, the router looks for a new release as this opens.
 */
export function useFirmware({ looks = false } = {}): { firmware?: Firmware; spec?: FirmwareSpec; save: (change: Partial<FirmwareSpec>) => Promise<boolean> } {
  const [told, setTold] = useState<Told>()
  // Counts the answers that came: one asked for before the last is older than it.
  const answers = useRef(0)
  const heard = useCallback((data: Schemas['Firmware']) => {
    answers.current++
    setTold({ status: data.status, spec: data.spec as FirmwareSpec })
  }, [])

  useEffect(() => {
    let current = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const ask = () => {
      const before = answers.current
      api.GET('/api/v1/system/firmware').then(
        ({ data }) => {
          if (current && data && answers.current === before) heard(data)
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
  }, [heard])

  const reachable = useReachable()
  const without = told?.status.releases?.unreachable ?? false
  useEffect(() => {
    if (!looks || !reachable) return
    const look = () => void write(api.POST('/api/v1/system/firmware/check'), SILENT)
    if (!without) return look()
    const again = setInterval(look, LOOK_AGAIN)
    return () => clearInterval(again)
  }, [looks, reachable, without])

  const save = async (change: Partial<FirmwareSpec>) => {
    const { data } = await write(api.PATCH('/api/v1/system/firmware', { body: { spec: change } }))
    if (data) heard(data)
    return !!data
  }
  return { firmware: told?.status, spec: told?.spec, save }
}

/** The day and minute, in the browser's own language. */
const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })

/** What the router knows of the newest release of `ring`, in one line; `null` when it is there to upgrade to. */
export function releasesLine({ newest, checked_at, unreachable }: Schemas['Releases'], ring: Ring): string | null {
  if (unreachable) return `Couldn't look for new versions${checked_at ? ` since ${WHEN.format(new Date(checked_at))}` : ''}`
  if (!checked_at) return 'Looking for new versions…'
  if (!newest) return `No ${ring} version yet`
  if (newest.compared === 'older') return `The newest ${ring} version is ${newest.version}`
  return newest.compared === 'running' ? 'Up to date' : null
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

/** Starts the upgrade from `file`, an upgrade file or a release: the router answers its job. */
export function upgrade(file: string) {
  return api.POST('/api/v1/system/firmware/upgrade', { body: { file } })
}
