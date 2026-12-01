// The sign-in page, for a browser with no session once the admin password exists: it takes the
// password, and nothing else. A real `current-password` field with a hidden `root` username, so a
// password manager fills in the right thing. A wrong password outlines the field red: the state
// is in the control.
import { useState, type FormEvent } from 'react'
import { api } from '../api/client'
import { ActionBar } from '../ui/ActionBar'
import { PasswordField } from '../ui/PasswordField'
import { refuseUnreachable } from '../ui/Refusal'

export function SignInPage({ onSignedIn }: { onSignedIn: () => void }) {
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [busy, setBusy] = useState(false)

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
        </div>
        <div className="pb-safe sticky bottom-0 -mx-5 bg-slate-100/95 px-5 pt-3 pb-5 backdrop-blur">
          <ActionBar actions={[{ label: password ? 'Sign in' : 'Sign in · needs the password', primary: true, leaves: true, disabled: !password, pending: busy, form: 'sign-in' }]} />
        </div>
      </form>
    </div>
  )
}
