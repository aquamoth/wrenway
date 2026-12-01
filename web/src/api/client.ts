// The REST client, typed from schema.d.ts, which is generated from the OpenAPI document that the
// Rust code produces (`pnpm gen:api`). Never edit openapi.json or schema.d.ts by hand.
//
// Every request has a time limit (`REQUEST_WITHIN`), its answer included. A request that hasn't been
// answered by then is abandoned (aborted), and so is one that can't get through at all: the client
// answers it itself with `UNREACHABLE`, as an error, and nothing that comes later reaches the page. A
// request that waited in the browser while a cable was out, and got through once it was back, would
// otherwise move the page on half a minute after the tap (docs/design/interaction.md: Requests).
import createClient from 'openapi-fetch'
import type { components, paths } from './schema'

/** How long a request to the appliance may take, answer included, in milliseconds. */
export const REQUEST_WITHIN = 8_000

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
 * Sends `request` and reads its answer whole, both within `REQUEST_WITHIN`, or answers `UNREACHABLE`.
 * The abort drops the request in the browser, so an answer that comes later is never seen.
 */
async function timed(request: Request): Promise<Response> {
  try {
    const response = await fetch(request, { signal: AbortSignal.timeout(REQUEST_WITHIN) })
    const body = await response.arrayBuffer()
    return new Response(NO_BODY.has(response.status) ? null : body, response)
  } catch {
    return new Response(JSON.stringify(UNREACHABLE), { status: 503, headers: { 'Content-Type': 'application/json' } })
  }
}

/**
 * Same origin: the core serves the web UI, and in development Vite forwards /api to a core.
 *
 * The browser sends the session cookie by itself; the page never sees it. Every request carries
 * the anti-forgery header, which the core requires on every write: a page of another site can't
 * add it, so it proves the request came from this web UI.
 */
export const api = createClient<paths>({ headers: { 'Wrenway-Anti-Forgery': '1' }, fetch: timed })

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
export type BlockSpec = Schemas['BlockSpec']
export type Block = Schemas['Block']
export type Day = Schemas['Day']
export type OverrideKind = Schemas['OverrideKind']
export type Infrastructure = Schemas['Infrastructure']
export type Job = Schemas['Job']
export type Wifi = Schemas['Wifi']

/** The longest name a device or an access group can have, in characters, as the appliance takes it (`MAX_NAME` in crates/core/src/state/mod.rs). */
export const MAX_NAME = 64

/** The most bytes a Wi-Fi name can have, so 32 plain characters (`MAX_WIFI_NAME` in crates/core/src/state/wifi.rs). */
export const MAX_WIFI_NAME = 32
/** The fewest and most characters a Wi-Fi password can have (`MIN_WIFI_PASSWORD` and `MAX_WIFI_PASSWORD` in crates/core/src/state/wifi.rs). */
export const MIN_WIFI_PASSWORD = 8
export const MAX_WIFI_PASSWORD = 63
