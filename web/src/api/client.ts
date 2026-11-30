// The REST client, typed from schema.d.ts, which is generated from the OpenAPI document that the
// Rust code produces (`pnpm gen:api`). Never edit openapi.json or schema.d.ts by hand.
import createClient from 'openapi-fetch'
import type { components, paths } from './schema'

/**
 * Same origin: the core serves the web UI, and in development Vite forwards /api to a core.
 *
 * The browser sends the session cookie by itself; the page never sees it. Every request carries
 * the anti-forgery header, which the core requires on every write: a page of another site can't
 * add it, so it proves the request came from this web UI.
 */
export const api = createClient<paths>({ headers: { 'Wrenway-Anti-Forgery': '1' } })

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
