// The banner a page shows while it came to the router at its address on the old network (#320,
// ./oldAddress.ts): "You're on the old network. Reconnect to get a new address. This one stops working
// in 5:42.", counting down each second. Only such a page shows it, never one at the router's own
// range, and only once the other DHCP server is silenced: while it still hands out addresses,
// reconnecting would only get one of its own again.
//
// Every page has it, sign-in and the wizard's included (App.tsx): at the very top, in the page's flow,
// so it covers nothing and wraps on a narrow screen. It stays at the top as the page scrolls. The
// strip that says the page has lost the router goes over it meanwhile.
import { countdown, useOldAddress } from './oldAddress'

export function OldAddressBanner() {
  const left = useOldAddress()
  if (left === undefined) return null
  return (
    <div role="alert" className="pt-safe sticky top-0 z-40 border-b border-amber-300 bg-amber-100 text-sm text-amber-950">
      <p className="mx-auto max-w-3xl px-4 py-2">
        <span className="font-semibold">You're on the old network.</span> Reconnect to get a new address. This one stops working in{' '}
        <span className="tabular-nums">{countdown(left)}</span>.
      </p>
    </div>
  )
}
