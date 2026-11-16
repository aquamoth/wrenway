// The REST client, typed from schema.d.ts, which is generated from the OpenAPI document that the
// Rust code produces (`pnpm gen:api`). Never edit openapi.json or schema.d.ts by hand.
import createClient from 'openapi-fetch'
import type { components, paths } from './schema'

/** Same origin: the core serves the web UI, and in development Vite forwards /api to a core. */
export const api = createClient<paths>()

export type Schemas = components['schemas']
export type Device = Schemas['Device']
export type ApiError = Schemas['ApiError']
