// The REST client, typed from schema.d.ts, which is generated from the OpenAPI document that the
// Rust code produces (`pnpm gen:api`). Never edit openapi.json or schema.d.ts by hand.
//
// Every request has a time limit (`REQUEST_WITHIN`), its answer included. A request that hasn't been
// answered by then is abandoned (aborted), and so is one that can't get through at all: the client
// answers it itself with `UNREACHABLE`, as an error, and nothing that comes later reaches the page. A
// request that waited in the browser while a cable was out, and got through once it was back, would
// otherwise move the page on half a minute after the tap (docs/design/interaction.md: Requests).
//
// Abandoning a request in the browser doesn't stop its bytes: they may still reach the appliance once
// the link is back. So every write carries a deadline (`Wrenway-Deadline`), by the core's own clock as
// its heartbeat tells it (api/live.ts), and the core refuses one that arrives later, doing nothing:
// what the page gave up never acts. The deadline leaves room for the work and the answer within
// `REQUEST_WITHIN` (`ARRIVE_WITHIN`). Before the page has heard the core's clock, a write goes without.
//
// A request that carries or fetches a configuration file (a restore, an install that brings one, a
// download) may take the router longer to answer: it opens the file with the password, which takes a
// second of work on purpose, and a restore hands the new configuration over before it answers, which
// may restart the LAN's ports. Such a request goes with `fileRequest`, whose time limit is
// `FILE_REQUEST_WITHIN`, and longer for a large file. Its deadline is the same: it is about the request reaching the router, which
// the core checks before it reads the file, not about the answer.
import createClient from 'openapi-fetch'
import { coreClock } from './live'
import type { components, paths } from './schema'

/** How long a request to the appliance may take, answer included, in milliseconds. */
export const REQUEST_WITHIN = 8_000

/**
 * How long a request that carries or fetches a configuration file may take, answer included, in
 * milliseconds, before what its size adds.
 */
export const FILE_REQUEST_WITHIN = 60_000

/** The slowest a configuration file is waited for, in bytes per millisecond: 4 Mbit/s. */
const FILE_PACE = 500

/**
 * How long a write may take to reach the appliance, in milliseconds: the rest of `REQUEST_WITHIN` is
 * for its work and its answer. One that arrives later is refused by the core, and does nothing.
 */
const ARRIVE_WITHIN = 6_000

/** The header a write's deadline goes in (`DEADLINE` in crates/core/src/api/deadline.rs). */
const DEADLINE = 'Wrenway-Deadline'

/** Requests that only read: they need no deadline, since one that comes late changes nothing. */
const READS = new Set(['GET', 'HEAD', 'OPTIONS'])

/**
 * What the client answers, as an error, for a request that didn't get through, or wasn't answered in
 * time. Its code is the client's own: the appliance has no such code.
 */
export const UNREACHABLE = { code: 'unreachable', message: "Couldn't reach the router. Try again." } as const

/** Whether `error` is the client's own answer for a request that didn't get through in time. */
export const isUnreachable = (error: unknown): boolean => (error as { code?: unknown } | undefined)?.code === UNREACHABLE.code

/** Statuses whose answer has no body. */
const NO_BODY = new Set([101, 204, 205, 304])

/**
 * How the client sends a request: with its deadline when it writes, reading its answer whole, both
 * within `limit` milliseconds, or answering `UNREACHABLE`.
 * The abort drops the request in the browser, so an answer that comes later is never seen.
 */
export function within(limit: number) {
  return async function timed(request: Request): Promise<Response> {
    const now = coreClock()
    if (now !== undefined && !READS.has(request.method)) request.headers.set(DEADLINE, String(Math.floor(now + ARRIVE_WITHIN)))
    try {
      const response = await fetch(request, { signal: AbortSignal.timeout(limit) })
      const body = await response.arrayBuffer()
      return new Response(NO_BODY.has(response.status) ? null : body, response)
    } catch {
      return new Response(JSON.stringify(UNREACHABLE), { status: 503, headers: { 'Content-Type': 'application/json' } })
    }
  }
}

/**
 * Same origin: the core serves the web UI, and in development Vite forwards /api to a core.
 *
 * The browser sends the session cookie by itself; the page never sees it. Every request carries
 * the anti-forgery header, which the core requires on every write: a page of another site can't
 * add it, so it proves the request came from this web UI.
 */
export const api = createClient<paths>({ headers: { 'Wrenway-Anti-Forgery': '1' }, fetch: within(REQUEST_WITHIN) })

/** The option of a request that carries or fetches a configuration file of `bytes`: its longer time limit. */
export const fileRequest = (bytes: number) => ({ fetch: within(FILE_REQUEST_WITHIN + bytes / FILE_PACE) })

export type Schemas = components['schemas']
export type Device = Schemas['Device']
export type Group = Schemas['Group']
export type Revision = Schemas['Revision']
export type Access = Schemas['Access']
export type Setup = Schemas['Setup']
export type Step = Schemas['Step']
export type Wan = Schemas['Wan']
export type Schedule = Schemas['Schedule']
export type ScheduleSpec = Schemas['ScheduleSpec']
export type ReservedAddress = Schemas['ReservedAddress']
export type BlockSpec = Schemas['BlockSpec']
export type Block = Schemas['Block']
export type Day = Schemas['Day']
export type OverrideKind = Schemas['OverrideKind']
export type Infrastructure = Schemas['Infrastructure']
export type Anomaly = Schemas['Anomaly']
export type Job = Schemas['Job']
export type Wifi = Schemas['Wifi']
export type Plugin = Schemas['Plugin']
export type PluginSetting = Schemas['PluginSetting']

/** The longest name a device or an access group can have, in characters, as the appliance takes it (`MAX_NAME` in crates/core/src/state/mod.rs). */
export const MAX_NAME = 64

/** The most bytes a Wi-Fi name can have, so 32 plain characters (`MAX_WIFI_NAME` in crates/core/src/state/wifi.rs). */
export const MAX_WIFI_NAME = 32
/** The fewest and most characters a Wi-Fi password can have (`MIN_WIFI_PASSWORD` and `MAX_WIFI_PASSWORD` in crates/core/src/state/wifi.rs). */
export const MIN_WIFI_PASSWORD = 8
export const MAX_WIFI_PASSWORD = 63

/** The most characters a plugin's text setting can have (`MOST_TEXT` in crates/plugin-file/src/settings.rs). */
export const MAX_PLUGIN_TEXT = 1000
