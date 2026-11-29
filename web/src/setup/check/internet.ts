import type { Wan } from '../../api/client'

/** What the WAN row shows: its state in a few words, in the colour of that state, and what the
 *  owner can do about it when something is wrong. */
export type InternetState = { text: string; color: string; hint?: string }

/** The neutral colour of a row that claims nothing: still checking, or nothing to check. */
export const GREY = 'text-slate-500'
const AMBER = 'text-amber-700'
const GREEN = 'text-emerald-700'

export function internetState(wan: Wan): InternetState {
  const { port } = wan.spec
  if (wan.status.checking) return { text: 'Checking…', color: GREY }
  if (port == null) {
    return { text: 'No internet cable', color: AMBER, hint: 'Plug the internet cable into a free port' }
  }
  // Only a WAN set by hand is on a port with no lease: the cable goes there.
  if (!wan.status.lease) {
    return { text: `Port ${port} · No internet cable`, color: AMBER, hint: `Plug the internet cable into port ${port}` }
  }
  if (!wan.status.internet) {
    return { text: `Port ${port} · No internet`, color: AMBER, hint: 'The internet cable is in, but no internet comes through' }
  }
  return { text: `Port ${port} · Connected`, color: GREEN }
}
