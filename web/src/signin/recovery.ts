// Whether the recovery is open to this device (GET /api/v1/system/recovery): the router started less
// than 10 minutes ago, and for a minute at least it has heard this device and nothing else, on one of
// its ports, or on the setup Wi-Fi that a router with one port brings back when it starts with nothing
// in it (docs/design/first-boot.md: Regaining access), and whether that is on its Wi-Fi, so a page
// names no cable to a device that has none. It answers before sign-in. The sign-in
// page asks when it opens and every few seconds after, since the recovery closes by itself: ten
// minutes after the router started, or as soon as another device is heard. A request that doesn't
// get through leaves the last answer as it was.
import { useEffect, useState } from 'react'
import { api } from '../api/client'

/** How often the sign-in page asks again. */
const ASK_EVERY_MS = 3000

export type Recovery = { open: boolean; onWifi: boolean }

export function useRecovery(): Recovery {
  const [recovery, setRecovery] = useState<Recovery>({ open: false, onWifi: false })
  useEffect(() => {
    let stopped = false
    const ask = async () => {
      try {
        const { data } = await api.GET('/api/v1/system/recovery')
        if (data && !stopped) setRecovery({ open: data.status.open, onWifi: data.status.on_wifi })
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
  return recovery
}
