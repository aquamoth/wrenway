// The sign-in page, for a browser with no session once the admin password exists: it takes the
// password, and nothing else. A real `current-password` field with a hidden `root` username, so a
// password manager fills in the right thing. A wrong password outlines the field red: the state
// is in the control.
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
import { useState, type FormEvent } from 'react'
import { api } from '../api/client'
import { ActionBar } from '../ui/ActionBar'
import { PasswordField } from '../ui/PasswordField'
import { refuseUnreachable } from '../ui/Refusal'
import { FactoryResetPage } from './FactoryResetPage'
import { RestorePage } from './RestorePage'
import { useRecoveryOpen } from './recovery'

export function SignInPage({ onSignedIn }: { onSignedIn: () => void }) {
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [busy, setBusy] = useState(false)
  const [resetting, setResetting] = useState(false)
  const [restoring, setRestoring] = useState(false)
  const alone = useRecoveryOpen()

  if (resetting && alone) return <FactoryResetPage onBack={() => setResetting(false)} />
  // Not only while alone: once restored, the router starts again, and the page stays until it reloads.
  if (restoring) return <RestorePage onBack={() => setRestoring(false)} />

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!password || busy) return
    setBusy(true)
    try {
      const { response, error } = await api.POST('/api/v1/accounts/{id}/sessions', { params: { path: { id: 'root' } }, body: { password } })
      if (response.ok) onSignedIn()
      // A request that didn't get through says so over the screen: the password may be right.
      else if (!refuseUnreachable(error)) setWrong(true)
    } finally {
      setBusy(false)
    }
  }

  // Without a password the label says only what it needs, on one line at phone width.
  const signIn = alone ? 'Sign in and trust this device' : 'Sign in'
  return (
    <div className="pt-safe">
      <form id="sign-in" onSubmit={submit} className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as a wizard step's title, under its row of Back and the progress bars (h-9, then mt-8). */}
        <h1 className="mt-17 text-center text-3xl font-bold">Sign in</h1>
        <div className="mt-8 flex-1 pb-8">
          <input type="text" name="username" autoComplete="username" value="root" readOnly hidden />
          <p className="mb-6 text-slate-600">Type the router's admin password.</p>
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
                  setRestoring(true)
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
          <ActionBar actions={[{ label: password ? signIn : 'Sign in · needs the password', primary: true, leaves: true, disabled: !password, pending: busy, form: 'sign-in' }]} />
        </div>
      </form>
    </div>
  )
}
