// Says that this page watches something, while it does (#340, #386): at once, then every 10 seconds,
// within the 15 a watch lasts, so the router reads it more often meanwhile. A page in the background
// says nothing, and says it again as soon as it is in front.
import { useEffect } from 'react'

/** How often the page says again that it watches: well within the 15 seconds a watch lasts. */
const WATCH_AGAIN_MS = 10_000

/** Says `say` for as long as `on`. Give the same `say` on every render: a new one is said at once. */
export function useWatching(say: () => Promise<unknown>, on: boolean) {
  useEffect(() => {
    if (!on) return
    const said = () => {
      if (document.visibilityState !== 'visible') return
      // Nothing to show for one that went unsaid: what it watches is read less often, that's all.
      say().catch(() => {})
    }
    said()
    const again = setInterval(said, WATCH_AGAIN_MS)
    document.addEventListener('visibilitychange', said)
    return () => {
      clearInterval(again)
      document.removeEventListener('visibilitychange', said)
    }
  }, [say, on])
}
