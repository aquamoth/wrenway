// The sign-in page, for a browser with no session once the admin password exists: it takes the
// password, and nothing else. A real `current-password` field with a hidden username (the account,
// api/account.ts), so a password manager fills in the right thing. A refusal shows its words over the
// screen, as every refusal does ("Incorrect admin password.", docs/design/first-boot.md); a wrong
// password also outlines the field red: the state is in the control. Any other refusal leaves the
// field as it is: the password may be right.
//
// The recovery (docs/design/first-boot.md: Regaining access): while this device is alone with the
// router, soon after it started (signin/recovery.ts), the same page offers both ways back in, and the
// controls say which is which, with no line of their own:
//
// - **Signing in** with the password is the recovery sign-in: it makes this device trusted, in
//   Home, whatever its access group, and keeps everything else. The button says so: "Sign in and
//   trust this device".
// - **Factory reset**, a red text button under the password field, is the last resort for a
//   password that is gone too. It needs no password, and leads to a page of its own that explains
//   what is lost (signin/FactoryResetPage.tsx).
// - **Restore a configuration**, a text button above it, brings back a file downloaded earlier, with
//   that file's password: the way back for a forgotten password when the file's is known
//   (signin/RestorePage.tsx).
//
// Both are gone again as soon as the recovery closes; a restore page already open stays, and the
// router refuses it once the recovery is closed.
//
// A page that followed its device to the router's address in its new subnet, and whose sign-in
// handed over was refused there (`moved`, #195, api/handoff.ts), says so in its one line of text.
import { useState, type FormEvent } from 'react'
import { signIn } from '../api/account'
import { write } from '../api/write'
import { ActionBar } from '../ui/ActionBar'
import { AccountName, PasswordField } from '../ui/PasswordField'
import { FactoryResetPage } from './FactoryResetPage'
import { RestorePage } from './RestorePage'
import { useRecovery } from './recovery'

export function SignInPage({ onSignedIn, moved = false }: { onSignedIn: () => void; moved?: boolean }) {
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [busy, setBusy] = useState(false)
  const [resetting, setResetting] = useState(false)
  // Where this device was when the restore page opened: the recovery may close while it is shown.
  const [restoring, setRestoring] = useState<{ onWifi: boolean } | null>(null)
  const { open: alone, onWifi } = useRecovery()

  if (resetting && alone) return <FactoryResetPage onBack={() => setResetting(false)} />
  // Not only while alone: once restored, the router starts again, and the page stays until it reloads.
  if (restoring) return <RestorePage onWifi={restoring.onWifi} onBack={() => setRestoring(null)} />

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!password || busy) return
    setBusy(true)
    try {
      const { refusal } = await write(signIn(password))
      if (!refusal) onSignedIn()
      else if (refusal.code === 'wrong_password') setWrong(true)
    } finally {
      setBusy(false)
    }
  }

  // Without a password the label says only what it needs, on one line at phone width.
  const label = alone ? 'Sign in and trust this device' : 'Sign in'
  return (
    <div className="pt-safe">
      <form id="sign-in" onSubmit={submit} className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as a wizard step's title, under its row of Back and the progress bars (h-9, then mt-8). */}
        <h1 className="mt-17 text-center text-3xl font-bold">Sign in</h1>
        <div className="mt-8 flex-1 pb-8">
          <AccountName />
          <p className="mb-6 text-slate-600">{moved ? "The router's address changed. Type the admin password to sign in again." : "Type the router's admin password."}</p>
          <PasswordField
            label="Admin password"
            value={password}
            onChange={(value) => {
              setPassword(value)
              setWrong(false)
            }}
            autoComplete="current-password"
            invalid={wrong}
          />
          {alone && (
            <div className="mt-4">
              <button
                type="button"
                onClick={(e) => {
                  e.currentTarget.blur()
                  setRestoring({ onWifi })
                }}
                className="min-h-11 w-full rounded-xl font-semibold text-blue-600 active:bg-blue-50"
              >
                Restore a configuration
              </button>
              <button
                type="button"
                onClick={(e) => {
                  e.currentTarget.blur()
                  setResetting(true)
                }}
                className="min-h-11 w-full rounded-xl font-semibold text-red-600 active:bg-red-50"
              >
                Factory reset
              </button>
            </div>
          )}
        </div>
        <div className="pb-safe sticky bottom-0 -mx-5 bg-slate-100/95 px-5 pt-3 pb-5 backdrop-blur">
          <ActionBar actions={[{ label: password ? label : 'Sign in · needs the password', primary: true, leaves: true, disabled: !password, pending: busy, form: 'sign-in' }]} />
        </div>
      </form>
    </div>
  )
}
