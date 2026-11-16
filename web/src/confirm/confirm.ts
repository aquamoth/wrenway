// The web UI confirms a risky change it made by itself (docs/design/rest-api.md): a risky change,
// such as a rollback, is applied at once and reverts in 90 seconds unless the client that made it
// confirms, once it reaches the appliance again under the new state. Nobody taps anything.
//
// After making one, this page closes its live socket and opens a new one. When the new socket's
// first snapshot of the confirm window arrives, a new connection got through under the new state:
// the change didn't cut this browser off, so the page confirms the window, by its id. Should the
// change have cut it off, the socket can't reconnect, nothing is confirmed, and the change reverts.
//
// Only the page that made a risky change confirms: every other one only shows the banner. A risky
// change made while a window is open joins it, and the change answers that window, so the page
// confirms the whole window, every change in it alike: they are confirmed or reverted together. A
// change that isn't risky (a rename) joins an open window too, but the page that made it confirms
// nothing. The window is kept for this tab (sessionStorage), so a page reloaded meanwhile still
// confirms it, once its first snapshot arrives (`ConfirmOnLoad`).
import { useEffect, useRef } from 'react'
import { api } from '../api/client'
import { reconnected, useLive } from '../api/live'

const KEY = 'wrenway-confirm-window'

/** Confirms window `id`, which a risky change this page made opened, once the page reaches the appliance again. */
export async function confirmWhenReconnected(id: string) {
  remember(id)
  await confirmIfOpen(id, await reconnected('confirm_window'))
}

/** Confirms window `id` when `windows`, a fresh snapshot of the confirm window, still has it open. */
async function confirmIfOpen(id: string, windows: { id: string }[]) {
  forget(id)
  if (windows.some((w) => w.id === id)) await api.POST('/api/v1/changesets/pending/confirm', { body: { id } })
}

/** On a page that loaded while a change it made was pending: its first snapshot confirms it. */
export function ConfirmOnLoad() {
  const windows = useLive('confirm_window')
  // Only the first snapshot after the page loaded: later ones belong to `confirmWhenReconnected`.
  const done = useRef(false)
  useEffect(() => {
    if (!windows || done.current) return
    done.current = true
    const id = remembered()
    if (id) void confirmIfOpen(id, windows)
  }, [windows])
  return null
}

// The tab's storage can be refused (a private window, blocked site data): then a reload only loses
// the confirm, and the change reverts, which is the safe side.
function remember(id: string) {
  try {
    sessionStorage.setItem(KEY, id)
  } catch {
    // Nothing to keep it in.
  }
}

function remembered(): string | null {
  try {
    return sessionStorage.getItem(KEY)
  } catch {
    return null
  }
}

function forget(id: string) {
  try {
    if (sessionStorage.getItem(KEY) === id) sessionStorage.removeItem(KEY)
  } catch {
    // Nothing was kept.
  }
}
