// Where a chart's figures come from (#386, #387): the REST route and the live topic of the whole home,
// a device, an access group or a port.
import { api, type Schemas } from '../api/client'
import { onLive } from '../api/live'
import type { Source } from './follower'
import { DELETED, ONLY, Recording, type Reading } from './recording'

/** What traffic a chart is of. */
export type Of = { kind: 'home' } | { kind: 'device' | 'group'; id: string } | { kind: 'port'; item: string; port: number }

/** What usage there is of: all but a port. */
export type UsageOf = Exclude<Of, { kind: 'port' }>

export const HOME: UsageOf = { kind: 'home' }

/** `of` as one word, to tell one from another. */
export const keyOf = (of: Of): string => (of.kind === 'home' ? 'home' : of.kind === 'port' ? `port ${of.item} ${of.port}` : `${of.kind} ${of.id}`)

/** Why a read failed, in the appliance's words, or the client's. */
const why = (error: unknown): string => (error as { message?: string } | undefined)?.message ?? "Couldn't read it. Try again."

export function sourceOf(of: Of): Source {
  return {
    history: async () => {
      const { data, error } = await history(of)
      return data ? { recording: new Recording(data, of.kind === 'home'), now: data.now } : { failed: why(error) }
    },
    live: (heard) => {
      if (of.kind === 'port')
        return onLive('port_traffic', (items) => {
          const reading = items.find((i) => i.id === of.item)
          if (reading) heard(one(reading, reading.ports.find((p) => p.port === of.port)))
        })
      return onLive('traffic', ([reading]) => {
        if (!reading) return
        if (of.kind === 'device') heard(one(reading, reading.devices.find((d) => d.device === of.id)))
        else if (of.kind === 'group') heard(one(reading, reading.groups.find((g) => g.group === of.id)))
        else heard({ at: reading.at, seconds: reading.seconds, bytes: reading.groups.map((g) => ({ lane: g.group ?? DELETED, received: g.received_bytes, sent: g.sent_bytes })) })
      })
    },
  }
}

/** A reading of one device, group or port: one that isn't in it carried nothing. */
const one = ({ at, seconds }: { at: number; seconds: number }, bytes?: { received_bytes: number; sent_bytes: number }): Reading => ({
  at,
  seconds,
  bytes: [{ lane: ONLY, received: bytes?.received_bytes ?? 0, sent: bytes?.sent_bytes ?? 0 }],
})

function history(of: Of) {
  if (of.kind === 'home') return api.GET('/api/v1/traffic')
  if (of.kind === 'port') return api.GET('/api/v1/infrastructure/{id}/ports/{port}/traffic', { params: { path: { id: of.item, port: of.port } } })
  if (of.kind === 'device') return api.GET('/api/v1/devices/{id}/traffic', { params: { path: { id: of.id } } })
  return api.GET('/api/v1/groups/{id}/traffic', { params: { path: { id: of.id } } })
}

/** The usage of `of` in the `period` that `date` is in, today's without one; or why it can't be read. */
export async function readUsage(of: UsageOf, period: Schemas['UsagePeriod'], date?: string): Promise<{ usage: Schemas['Usage'] } | { failed: string }> {
  const query = { period, date }
  const { data, error } = await (of.kind === 'home'
    ? api.GET('/api/v1/usage', { params: { query } })
    : of.kind === 'device'
      ? api.GET('/api/v1/devices/{id}/usage', { params: { path: { id: of.id }, query } })
      : api.GET('/api/v1/groups/{id}/usage', { params: { path: { id: of.id }, query } }))
  return data ? { usage: data } : { failed: why(error) }
}
