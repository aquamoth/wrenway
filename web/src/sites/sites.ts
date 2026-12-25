// Which sites were used, and for how long (#390), as the appliance tells them (`SitesUsed`), and how it
// reads. Plain logic, no React.
import { api, type Schemas } from '../api/client'

export type SitesUsed = Schemas['SitesUsed']
export type SiteUsed = Schemas['SiteUsed']
export type SitesPeriod = Schemas['SitesPeriod']

/** Whose sites. */
export type SitesOf = { kind: 'device' | 'group'; id: string }

export const PERIODS = { Day: 'day', Week: 'week', Month: 'month' } as const satisfies Record<string, SitesPeriod>
export type PeriodName = keyof typeof PERIODS

/** How many sites a list shows until the rest is asked for. */
export const AT_FIRST = 10

/** How long something was used: "45 min", "1 h", "3 h 20 min". */
export function timeText(minutes: number): string {
  const [hours, rest] = [Math.floor(minutes / 60), minutes % 60]
  return [hours && `${hours} h`, (rest || !hours) && `${rest} min`].filter(Boolean).join(' ')
}

export const bytesOf = (amount: { received_bytes: number; sent_bytes: number }): number => amount.received_bytes + amount.sent_bytes

/** The two sites used the longest today, on the row that opens the sheet. */
export const topText = (used: SitesUsed): string =>
  used.sites.length ? used.sites.slice(0, 2).map((site) => `${site.name} ${timeText(site.minutes)}`).join(' · ') : 'Nothing today'

/** Which sites `of` used in the `period` that `date` is in, today's without one; or why it can't be read. */
export async function readSites({ kind, id }: SitesOf, period: SitesPeriod, date?: string): Promise<{ used: SitesUsed } | { failed: string }> {
  const params = { path: { id }, query: { period, date } }
  const { data, error } = await (kind === 'device' ? api.GET('/api/v1/devices/{id}/sites', { params }) : api.GET('/api/v1/groups/{id}/sites', { params }))
  return data ? { used: data } : { failed: (error as { message?: string } | undefined)?.message ?? "Couldn't read it. Try again." }
}

/** Erases everything kept of the sites `of` used. */
export const eraseSites = ({ kind, id }: SitesOf) =>
  kind === 'device' ? api.DELETE('/api/v1/devices/{id}/sites', { params: { path: { id } } }) : api.DELETE('/api/v1/groups/{id}/sites', { params: { path: { id } } })
