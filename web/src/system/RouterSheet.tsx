// The Router's bottom sheet, opened from its row on the Network tab: the appliance itself, which the
// owner restarts, saves, restores or returns to first boot here (docs/design/first-boot.md: Factory
// reset, and The configuration file).
//
// - **Download configuration** and **Restart** are in the action bar, outside the danger zone. Each
//   confirms in place (docs/design/interaction.md: Confirm in place). Download asks for the admin
//   password, since the file is encrypted with it, and the bar turns into Download and Cancel; the
//   browser then saves the file, and the sheet is as it was. Restart's bar turns into Cancel and
//   "Restart now". Restarting leaves the sheet; while the box is down, the banner says the page can't
//   reach the router, and "Connected again" once it is back, with everything kept, the session too.
// - **The danger zone**, a card outlined red, says what restoring and a factory reset replace or
//   erase before anything is tapped, and holds both buttons. Each confirms in place too:
//   - **Restore a configuration**: the card asks for the file and the admin password (and the file's
//     own password only when the admin password doesn't open it), and the bar turns into a red "Erase
//     and restore" and Cancel. Once the router accepts it, it starts again on the file, the banner
//     covers the gap, and the page signs in again and reloads (system/useRestore.tsx).
//   - **Factory reset**: the card asks for the admin password, and the bar turns into a red "Erase
//     and shut down" and Cancel. Once the appliance accepts it, the page shows only that the router is
//     erasing everything and shutting down (system/ShutDownPage.tsx).
//   A wrong password outlines its field red, as on the sign-in page.
//
// None is in History but the restore, which is pending until a page confirms it: a restart changes
// nothing, a download neither, and a factory reset erases History too.
import { useId, useState, type FormEvent } from 'react'
import { api, isUnreachable } from '../api/client'
import type { SheetProps } from '../daily/sheets'
import type { Action } from '../ui/ActionBar'
import { BottomSheet } from '../ui/BottomSheet'
import { PasswordField } from '../ui/PasswordField'
import { refuse, refuseUnreachable } from '../ui/Refusal'
import { download } from './configuration'
import { shutDown } from './shutDown'
import { useRestore } from './useRestore'

/** The router's icon: its row's on the Network tab, and its sheet's. */
export const ROUTER_ICON = '📦'

/** What the sheet asks to be confirmed, if anything. */
type Confirming = 'download' | 'restart' | 'restore' | 'factory-reset' | null

/**
 * Asks the appliance to restart. Its answer may be lost as the box goes down, which is no refusal: the
 * banner then says the page can't reach the router, until it is back.
 */
async function restart() {
  const { error } = await api.POST('/api/v1/system/restart')
  if (error && !isUnreachable(error)) refuse(error.message)
}

/** A red text button in the danger zone. */
function DangerButton({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      onClick={(e) => {
        e.currentTarget.blur()
        onClick()
      }}
      className="min-h-11 w-full rounded-xl font-semibold text-red-600 active:bg-red-50"
    >
      {label}
    </button>
  )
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

  /** Sends what the password confirms, outlining the field red when the password is wrong. */
  const withPassword = (send: () => Promise<{ code: string; message: string } | undefined>) => async (event: FormEvent) => {
    event.preventDefault()
    if (!password || busy) return
    setBusy(true)
    try {
      const error = await send()
      if (!error) return
      // A request that didn't get through says so over the screen: the password may be right.
      if (refuseUnreachable(error)) return
      if (error.code === 'wrong_password') setWrong(true)
      else refuse(error.message)
    } finally {
      setBusy(false)
    }
  }

  const erase = withPassword(async () => {
    const { response, error } = await api.POST('/api/v1/system/factory-reset', { body: { password } })
    if (response.ok) shutDown()
    return response.ok ? undefined : (error ?? { code: 'unknown', message: 'The router refused.' })
  })

  const save = withPassword(async () => {
    const error = await download(password)
    if (!error) {
      setConfirming(null)
      setPassword('')
    }
    return error
  })

  const restore = useRestore({ path: '/api/v1/system/restore', form: 'restore', passwordLabel: 'Admin password', action: 'Erase and restore' })

  const needs = (label: string) => (password ? label : `${label} · needs the password`)
  let actions: Action[]
  if (confirming === 'restart') actions = [cancel, { label: 'Restart now', primary: true, leaves: true, onClick: restart }]
  else if (confirming === 'download') actions = [{ label: needs('Download'), primary: true, disabled: !password, pending: busy, form: 'download' }, cancel]
  else if (confirming === 'factory-reset') {
    actions = [{ label: needs('Erase and shut down'), primary: true, tone: 'danger', disabled: !password, pending: busy, form: 'factory-reset' }, cancel]
  } else if (confirming === 'restore') {
    actions = [{ label: restore.label, primary: true, tone: 'danger', disabled: !restore.ready, pending: restore.pending, form: 'restore' }, cancel]
  } else {
    actions = [
      { label: 'Download configuration', local: true, onClick: () => setConfirming('download') },
      { label: 'Restart', local: true, onClick: () => setConfirming('restart') },
      { label: 'Done', primary: true, leaves: true },
    ]
  }

  const passwordField = (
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
  )

  return (
    <BottomSheet open={open} onClose={onClose} label="Router" actions={actions}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">{ROUTER_ICON}</span>
        <h2 className="text-xl font-semibold">Router</h2>
      </div>
      {confirming === 'download' && (
        <form id="download" onSubmit={save} aria-label="Download configuration" className="mt-6 rounded-2xl bg-white p-4 shadow-sm">
          <p className="mb-3 text-slate-700">The file holds everything the router keeps, and it is locked with the admin password: you need it to restore the file.</p>
          <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
          {passwordField}
        </form>
      )}
      <section aria-labelledby={heading} className="mt-6 rounded-2xl bg-white p-4 shadow-sm ring-2 ring-red-500">
        <h3 id={heading} className="text-xs font-bold tracking-wide text-red-700 uppercase">Danger zone</h3>
        <p className="mt-2 text-slate-700">
          Restoring a configuration replaces everything on the router with what the file holds, History and certificate too. It reverts unless a page reaches the router afterwards.
        </p>
        <p className="mt-2 text-slate-700">
          A factory reset erases the router's configuration, accounts, sessions, agent grants, certificate, logs and statistics. Only its installed version stays. Then it shuts down, ready to hand on, and starts at first boot when it is turned on again.
        </p>
        {confirming === 'factory-reset' ? (
          <form id="factory-reset" onSubmit={erase} className="mt-4">
            <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
            {passwordField}
          </form>
        ) : confirming === 'restore' ? (
          <div className="mt-4">{restore.fields}</div>
        ) : (
          <div className="mt-3">
            <DangerButton label="Restore a configuration" onClick={() => setConfirming('restore')} />
            <DangerButton label="Factory reset" onClick={() => setConfirming('factory-reset')} />
          </div>
        )}
      </section>
    </BottomSheet>
  )
}
