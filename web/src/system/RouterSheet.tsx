// The Router's bottom sheet, opened from its row on the Network tab: the appliance itself, which the
// owner restarts or returns to first boot here (docs/design/first-boot.md: Factory reset).
//
// - **Restart** is in the action bar, outside the danger zone. It confirms in place, once: the bar
//   turns into Cancel and "Restart now" (docs/design/interaction.md: Confirm in place). Restarting
//   leaves the sheet; while the box is down, the banner says the page can't reach the router, and
//   "Connected again" once it is back, with everything kept, the session too.
// - **The factory reset** is in the danger zone, a card outlined red, which says what is lost
//   before anything is tapped. Its button there confirms in place too: the card asks for the admin
//   password, and the action bar turns into a red "Erase and shut down" and Cancel. A wrong password
//   outlines the field red, as on the sign-in page. Once the appliance accepts it, the page shows
//   only that the router is erasing everything and shutting down (system/ShutDownPage.tsx).
//
// Neither is in History: a restart changes nothing, and a factory reset erases History too.
import { useId, useState, type FormEvent } from 'react'
import { api, isUnreachable } from '../api/client'
import type { SheetProps } from '../daily/sheets'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { PasswordField } from '../ui/PasswordField'
import { refuse, refuseUnreachable } from '../ui/Refusal'
import { shutDown } from './shutDown'

/** The router's icon: its row's on the Network tab, and its sheet's. */
export const ROUTER_ICON = '📦'

/** What the sheet asks to be confirmed, if anything. */
type Confirming = 'restart' | 'factory-reset' | null

/**
 * Asks the appliance to restart. Its answer may be lost as the box goes down, which is no refusal: the
 * banner then says the page can't reach the router, until it is back.
 */
async function restart() {
  const { error } = await api.POST('/api/v1/system/restart')
  if (error && !isUnreachable(error)) refuse(error.message)
}

export function RouterSheet({ open, onClose }: SheetProps) {
  const [confirming, setConfirming] = useState<Confirming>(null)
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [busy, setBusy] = useState(false)
  const heading = useId()

  const cancel: Action = {
    label: 'Cancel',
    local: true,
    onClick: () => {
      setConfirming(null)
      setPassword('')
      setWrong(false)
    },
  }

  const erase = async (event: FormEvent) => {
    event.preventDefault()
    if (!password || busy) return
    setBusy(true)
    try {
      const { response, error } = await api.POST('/api/v1/system/factory-reset', { body: { password } })
      if (response.ok) shutDown()
      // A request that didn't get through says so over the screen: the password may be right.
      else if (refuseUnreachable(error)) return
      else if (error?.code === 'wrong_password') setWrong(true)
      else refuse(error?.message ?? 'The router refused.')
    } finally {
      setBusy(false)
    }
  }

  let actions: Action[]
  if (confirming === 'restart') actions = [cancel, { label: 'Restart now', primary: true, leaves: true, onClick: restart }]
  else if (confirming === 'factory-reset') {
    const label = password ? 'Erase and shut down' : 'Erase and shut down · needs the password'
    actions = [{ label, primary: true, tone: 'danger', disabled: !password, pending: busy, form: 'factory-reset' }, cancel]
  } else actions = [{ label: 'Restart', local: true, onClick: () => setConfirming('restart') }, { label: 'Done', primary: true, leaves: true }]

  return (
    <BottomSheet open={open} onClose={onClose} label="Router" actions={actions}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{ROUTER_ICON}</span>
        <h2 className="text-xl font-semibold">Router</h2>
      </div>
      <section aria-labelledby={heading} className="mt-6 rounded-2xl bg-white p-4 shadow-sm ring-2 ring-red-500">
        <h3 id={heading} className="text-xs font-bold tracking-wide text-red-700 uppercase">Danger zone</h3>
        <p className="mt-2 text-slate-700">
          A factory reset erases the router's configuration, accounts, sessions, agent grants, certificate, logs and statistics. Only its installed version stays. Then it shuts down, ready to hand on, and starts at first boot when it is turned on again.
        </p>
        {confirming === 'factory-reset' ? (
          <form id="factory-reset" onSubmit={erase} className="mt-4">
            <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
            <PasswordField
              label="Admin password"
              placeholder="Admin password"
              value={password}
              onChange={(value) => {
                setPassword(value)
                setWrong(false)
              }}
              autoComplete="current-password"
              invalid={wrong}
            />
          </form>
        ) : (
          <button
            type="button"
            onClick={(e) => {
              e.currentTarget.blur()
              setConfirming('factory-reset')
            }}
            className="mt-3 min-h-11 w-full rounded-xl font-semibold text-red-600 active:bg-red-50"
          >
            Factory reset
          </button>
        )}
      </section>
    </BottomSheet>
  )
}
