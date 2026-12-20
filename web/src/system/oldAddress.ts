// Whether this page came to the router at its address on the old network (GET
// /api/v1/system/old-address, #320): the address the router holds in another DHCP server's range,
// once that server is silenced. The router serves its own range by then, so this device gets a new
// address once it reconnects; the old one stops working when the router's own lease there would have
// run out. The router tells by the address the request reached, so a page opened by `router.local`
// over mDNS at that address knows too, which `location.hostname` alone can't tell.
//
// It answers before sign-in. Every page asks as it opens and every few seconds after, since the
// other server may be silenced, or heard again, at any time, and counts the seconds down by its own
// clock in between: the router's clock and the device's needn't agree. A request that doesn't get
// through leaves the last answer as it was.
import { useEffect, useState } from 'react'
import { api } from '../api/client'

/** How often a page asks again. */
const ASK_EVERY_MS = 5000

/**
 * The seconds left before the router's address on the old network stops working, when this page came
 * by it; `undefined` at any other address, and once the time is up.
 */
export function useOldAddress(): number | undefined {
  const [heard, setHeard] = useState<{ seconds: number; at: number }>()
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    let stopped = false
    const ask = async () => {
      try {
        const { data } = await api.GET('/api/v1/system/old-address')
        if (!data || stopped) return
        const seconds = data.status.stops_in_seconds
        setHeard(seconds == null ? undefined : { seconds, at: Date.now() })
        setNow(Date.now())
      } catch {
        // The router isn't answering just now: ask again at the next turn.
      }
    }
    void ask()
    const every = setInterval(() => void ask(), ASK_EVERY_MS)
    return () => {
      stopped = true
      clearInterval(every)
    }
  }, [])
  useEffect(() => {
    if (!heard) return
    const tick = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(tick)
  }, [heard])
  if (!heard) return undefined
  const left = heard.seconds - Math.floor((now - heard.at) / 1000)
  return left > 0 ? left : undefined
}

/** Seconds as a countdown shows them: `5:42`, or `1:05:42` from an hour up. */
export function countdown(seconds: number): string {
  const two = (n: number) => String(n).padStart(2, '0')
  const [h, m, s] = [Math.floor(seconds / 3600), Math.floor((seconds % 3600) / 60), seconds % 60]
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`
}
