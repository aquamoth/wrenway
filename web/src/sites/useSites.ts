// Which sites were used, read again twice a minute: the appliance counts them once a minute.
import { useEffect, useState } from 'react'
import { readSites, type SitesOf, type SitesPeriod, type SitesUsed } from './sites'

/** How long after an answer it is read again, and after a failure, in milliseconds. */
const [READ_AGAIN, SOONER] = [30_000, 5_000]

/** What is asked for: which period, and a day in it; today's without one. */
export type Asked = { period: SitesPeriod; date?: string }

/** Every one shown now, by what reads it at once. */
const shown = new Set<() => void>()

/** Reads all that is shown at once, as after some of it was erased. */
export const readAgain = () => shown.forEach((read) => read())

/** The last answer there is until the new one is here; and why the new one can't be read. Nothing is read unless it is `on`. */
export function useSites({ kind, id }: SitesOf, { period, date }: Asked, on = true): { used?: SitesUsed; failed?: string } {
  const [state, setState] = useState<{ used?: SitesUsed; failed?: string }>({})
  const [asks, setAsks] = useState(0)
  useEffect(() => {
    const again = () => setAsks((n) => n + 1)
    shown.add(again)
    return () => void shown.delete(again)
  }, [])
  useEffect(() => {
    if (!on) return
    let still = true
    let next: ReturnType<typeof setTimeout>
    const read = async () => {
      const answer = await readSites({ kind, id }, period, date)
      if (!still) return
      setState((was) => ('used' in answer ? answer : { ...was, ...answer }))
      next = setTimeout(() => void read(), 'used' in answer ? READ_AGAIN : SOONER)
    }
    void read()
    return () => {
      still = false
      clearTimeout(next)
    }
  }, [kind, id, period, date, on, asks])
  return state
}
