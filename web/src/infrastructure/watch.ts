// While a switch's or an access point's port panel is on the screen, the page says it watches it
// (#340, #341), so the router reads its ports every few seconds and each port's traffic is that of the
// last few seconds: at once, then every 10 seconds, within the 15 a watch lasts. A page in the
// background says nothing, and says it again as soon as it is in front. The router's own ports and an
// inferred switch's are read as they are anyway.
import { useEffect } from 'react'
import { api, type Infrastructure } from '../api/client'

/** How often the page says again that it watches: well within the 15 seconds a watch lasts. */
export const WATCH_AGAIN_MS = 10_000

export function useWatch(item: Infrastructure) {
  const { id } = item
  const watched = item.spec.kind !== 'appliance' && item.spec.kind !== 'inferred_switch'
  useEffect(() => {
    if (!watched) return
    const say = () => {
      if (document.visibilityState !== 'visible') return
      // Nothing to show for one that went unsaid: the traffic is that of its next reading.
      api.POST('/api/v1/infrastructure/{id}/watch', { params: { path: { id } } }).catch(() => {})
    }
    say()
    const again = setInterval(say, WATCH_AGAIN_MS)
    document.addEventListener('visibilitychange', say)
    return () => {
      clearInterval(again)
      document.removeEventListener('visibilitychange', say)
    }
  }, [id, watched])
}
