// While a port panel is on the screen, the router's, a switch's or an access point's, the page says it
// watches it (#340, #341, #344), so the router reads its ports every few seconds and each port's
// traffic is that of the last few seconds (api/watching.ts). An inferred switch's ports are read as
// they are anyway.
import { useCallback } from 'react'
import { api, type Infrastructure } from '../api/client'
import { useWatching } from '../api/watching'

export function useWatch(item: Infrastructure) {
  const { id } = item
  const say = useCallback(() => api.POST('/api/v1/infrastructure/{id}/watch', { params: { path: { id } } }), [id])
  useWatching(say, item.spec.kind !== 'inferred_switch')
}
