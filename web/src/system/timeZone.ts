// The time zone the router tells the time of day in (docs/design/upgrades.md), as
// `GET /api/v1/system/time-zone` says it: the browser's that saved the admin password, until the owner
// chooses another. None may be known, when that browser couldn't tell, or named one the router doesn't
// know: the router then runs on UTC until the owner chooses one.
import { useEffect, useState } from 'react'
import { api, type Schemas } from '../api/client'
import { useReachable } from '../api/live'
import { write } from '../api/write'

export type TimeZone = Schemas['TimeZone']

/** The router's time zone, `undefined` until it has answered, and `save`, which chooses another; it resolves `false` when the router refused. */
export function useTimeZone(): { timeZone?: TimeZone; save: (name: string) => Promise<boolean> } {
  const [timeZone, setTimeZone] = useState<TimeZone>()
  const reachable = useReachable()
  useEffect(() => {
    if (!reachable) return
    let current = true
    api.GET('/api/v1/system/time-zone').then(
      ({ data }) => {
        if (current && data) setTimeZone(data)
      },
      () => {},
    )
    return () => {
      current = false
    }
  }, [reachable])

  const save = async (name: string) => {
    const { data } = await write(api.PATCH('/api/v1/system/time-zone', { body: { spec: { name } } }))
    if (data) setTimeZone(data)
    return !!data
  }
  return { timeZone, save }
}

/** `zones` by the part of the world their names begin with, and those of none, such as `UTC`, last. */
export function byRegion(zones: string[]): { region: string; zones: { name: string; place: string }[] }[] {
  const regions = new Map<string, { name: string; place: string }[]>()
  for (const name of zones) {
    const slash = name.indexOf('/')
    const region = slash < 0 ? '' : name.slice(0, slash)
    const place = name.slice(slash + 1).replaceAll('_', ' ')
    regions.set(region, [...(regions.get(region) ?? []), { name, place }])
  }
  return [...regions].map(([region, zones]) => ({ region, zones })).sort((a, b) => Number(!a.region) - Number(!b.region))
}
