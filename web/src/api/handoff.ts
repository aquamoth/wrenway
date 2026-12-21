// A page that follows its device to the router's address in its new subnet (#195,
// docs/design/first-boot.md: "A page opened at the router's address follows its device").
//
// A name, `router.home.arpa` or `router.local` (or `wrenway.home.arpa` or `wrenway.local`), follows a
// device's move by itself: the box answers each with its address in the device's own subnet. An address doesn't. A page opened at the
// router's IPv4 address (the boot screen offers it under the names) loses the router once its
// device takes its address in another subnet, at Activate or at a move of its own device. While
// the appliance says this page's device is moving (`status.moving`), the page asks for a one-time
// sign-in to hand over (`POST /accounts/{id}/handoffs`), and asks again before it runs out. Once it has lost the router, it opens the router's address in the new subnet, carrying the
// token in the address's fragment, which no request sends anywhere. There the page takes the token
// out of its address at once, and, without a session at that address (a session's cookie belongs to
// the address it was set at), signs in with it; should that be refused, the sign-in page says why.
import type { Device } from './client'
import { api } from './client'
import { ACCOUNT } from './account'

/** The fragment's key that carries the token. */
const KEY = 'handoff'

/** How often a page that waits for its device to move asks for a fresh token: well within the 10 minutes one lasts. */
export const HANDOFF_REFRESH = 4 * 60_000

/** Whether `host` is an IPv4 address, as a page opened at the router's address has it. */
export function isAddress(host: string): boolean {
  const parts = host.split('.')
  return parts.length === 4 && parts.every((p) => /^\d{1,3}$/.test(p) && Number(p) <= 255)
}

/**
 * The router's address this page is to follow its device to: its address in the subnet the device
 * is moving to, while this page was opened at another of the router's addresses. None for a page
 * opened at a name, such as `router.home.arpa` or `wrenway.local`, which follows by itself.
 */
export function followTo(host: string, devices: Device[] | undefined): string | undefined {
  if (!isAddress(host)) return undefined
  const to = devices?.find((d) => d.status.this_device)?.status.moving?.router_address
  return to && to !== host ? to : undefined
}

/** This page at the router's address `to`, on the same port, with `token` in its fragment. */
export function followUrl(to: string, port: string, token: string): string {
  return `https://${to}${port ? `:${port}` : ''}/#${KEY}=${encodeURIComponent(token)}`
}

/** The token a fragment carries, if it carries one. */
export function tokenIn(hash: string): string | undefined {
  const token = new URLSearchParams(hash.replace(/^#/, '')).get(KEY)
  return token || undefined
}

let arrived: { token?: string } | undefined

/**
 * The token this page arrived with, taken out of its address the first time it is asked for, so it
 * is neither shown, bookmarked nor shared: it works once anyway.
 */
export function arrivedWith(): string | undefined {
  if (!arrived) {
    arrived = { token: tokenIn(window.location.hash) }
    if (arrived.token) window.history.replaceState(window.history.state, '', window.location.pathname + window.location.search)
  }
  return arrived.token
}

/** Asks the appliance for a one-time sign-in to hand over to this page at another address. */
export const handOff = () => api.POST('/api/v1/accounts/{id}/handoffs', { params: { path: { id: ACCOUNT } } })

/** Signs this browser in with a sign-in handed over; the appliance sets the session's cookie. */
export const signInHanded = (token: string) => api.POST('/api/v1/accounts/{id}/sessions', { params: { path: { id: ACCOUNT } }, body: { handoff: token } })
