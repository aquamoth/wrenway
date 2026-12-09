// Every request a control sends to change something goes through `write()`, which reports a refusal
// the one way the page does (docs/design/interaction.md: Refusal, Requests): in the appliance's own
// words, in the notification bar (ui/Refusal.tsx), and so does a request that didn't get through in
// time, in the client's words ("Couldn't reach the router. Try again.", api/client.ts). It answers
// what the request got: its data, or the refusal, which the control may also show in itself (a field
// outlined red).
//
// A control that has a place of its own for the appliance's words, such as a sheet's primary button
// ("Create · …"), a field outlined red, or a port outlined red, keeps them there: it writes
// `IN_PLACE`, and only a request that didn't get through goes to the bar, since those words are not
// about its value. A request no control waits for, such as the automatic confirm, writes `SILENT`.
// Anything else says which refusals are its own with `report`.
import { refuse } from '../ui/Refusal'
import { isUnreachable } from './client'

/** Why the appliance refused a request, in its own words; or the client's, for one that didn't get through. */
export type Refusal = { code: string; message: string }

/** A refusal that came without words of the appliance's, such as an error page from something in between. */
const WORDLESS: Refusal = { code: 'refused', message: 'The router refused.' }

export type Written<T> = {
  /** What the appliance answered, once it accepted the request. */
  data: T | undefined
  /** Why it refused, or that the request didn't get through; `undefined` once it accepted it. */
  refusal: Refusal | undefined
  response: Response
}

export type WriteOptions = {
  /** Which refusals go to the notification bar; every one, unless said otherwise. */
  report?: (refusal: Refusal) => boolean
}

/** The control shows the appliance's refusal in itself: only a request that didn't get through goes to the bar. */
export const IN_PLACE: WriteOptions = { report: isUnreachable }

/** No control waits for the request: nothing goes to the bar. */
export const SILENT: WriteOptions = { report: () => false }

/** Waits for `request`, a request of the client's (api/client.ts), and reports its refusal, if any. */
export async function write<T>(request: Promise<{ data?: T; error?: unknown; response: Response }>, { report = () => true }: WriteOptions = {}): Promise<Written<T>> {
  const { data, error, response } = await request
  const refusal = response.ok ? undefined : refusalOf(error)
  if (refusal && report(refusal)) refuse(refusal.message)
  return { data, refusal, response }
}

/** The refusal in an error answer: the appliance's code and words, when it has them. */
function refusalOf(error: unknown): Refusal {
  const { code, message } = (error ?? {}) as Partial<Record<keyof Refusal, unknown>>
  return typeof code === 'string' && typeof message === 'string' ? { code, message } : WORDLESS
}
