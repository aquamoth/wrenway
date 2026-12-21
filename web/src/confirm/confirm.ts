// A window is announced as soon as it is saved, before the hardware has necessarily changed.
// Wait for the handover, then open a fresh connection. Only that connection can prove that
// this device still reaches management. A join needs its own proof even at the same deadline.
import { useEffect } from 'react'
import { api } from '../api/client'
import { probe, useLive } from '../api/live'
import { SILENT, write } from '../api/write'

const RETRY_AFTER = 2000

/** Any signed-in page that still reaches the router can confirm the pending changes. */
export function ConfirmWhenReached() {
  const open = useLive('confirm_window')?.[0]
  const id = open?.id
  const revision = open?.status.revisions.at(-1)?.id
  useEffect(() => {
    if (!id || !revision) return
    let stopped = false
    void (async () => {
      while (!stopped) {
        const ready = await api.GET('/api/v1/changesets/pending', { params: { query: { for_probe: true } } })
        if (stopped || ready.response.status === 404) return
        if (ready.data) {
          if (ready.data.id !== id || ready.data.status.revisions.at(-1)?.id !== revision) return
          const fresh = await probe('confirm_window')
          if (stopped) return
          if (fresh) {
            if (fresh[0]?.id !== id || fresh[0].status.revisions.at(-1)?.id !== revision) return
            const { response } = await write(api.POST('/api/v1/changesets/pending/confirm', { body: { id, revision } }), SILENT)
            if (response.ok || response.status === 404) return
          }
        }
        // A failed handover or lost request needs a new proof once the router is back.
        await new Promise((resolve) => setTimeout(resolve, RETRY_AFTER))
      }
    })()
    return () => {
      stopped = true
    }
  }, [id, revision])
  return null
}

/** A window's length in words: "90 seconds", or in minutes from two on ("6½ minutes", Activate's). */
export function within(seconds: number): string {
  if (seconds < 120) return `${seconds} seconds`
  const minutes = Math.floor(seconds / 60)
  return `${minutes}${seconds % 60 >= 30 ? '½' : ''} minutes`
}
