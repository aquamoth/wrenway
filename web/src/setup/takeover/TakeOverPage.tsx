// What a browser sees while another device drives setup (docs/design/first-boot.md: one device
// drives setup at a time), grown from the TakeOver page on prototype/first-boot-journey. A second
// device that opens setup is told who is setting up the router and offered to take over; the
// device that lost setup to another is told "Setup moved to another device" and offered to take it
// back. Taking over moves setup here: the other device goes back to Untrusted and, once the admin
// password exists, is signed out.
//
// Before the password exists anyone may take over. Once it exists a signed-in browser takes over
// with a tap; one that was signed out by a takeover (`signIn`) types the password first, in a real
// `current-password` field with a hidden `root` username, so a password manager fills it in. The
// prototype's "Leave it there" is left out: there is nowhere to leave to.
import { useState, type FormEvent } from 'react'
import { signIn as signInWith } from '../../api/account'
import { api, isUnreachable, type Setup } from '../../api/client'
import { useLive } from '../../api/live'
import { useUnreachable } from '../../api/reach'
import { IN_PLACE, write } from '../../api/write'
import { ActionBar } from '../../ui/ActionBar'
import { AccountName, PasswordField } from '../../ui/PasswordField'

export function TakeOverPage({ moved, signIn, setup, onTookOver, onRefused }: {
  /** This browser drove setup until another device took it over. */
  moved: boolean
  /** This browser was signed out: taking over needs the admin password. */
  signIn: boolean
  /** Setup as this browser last heard it; none when it was signed out. */
  setup?: Setup
  /** Setup is driven from here now: the answer of the takeover. */
  onTookOver: (setup: Setup) => void
  /**
   * The takeover was refused: the password was saved meanwhile, so this browser must sign in, or the
   * appliance was activated. The app asks where setup is again, and shows that.
   */
  onRefused: () => void
}) {
  const [password, setPassword] = useState('')
  const [wrong, setWrong] = useState(false)
  const [busy, setBusy] = useState(false)
  const unreachable = useUnreachable()

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    // Enter in the field sends the form too: never while the router can't be reached.
    if ((signIn && !password) || busy || unreachable) return
    setBusy(true)
    try {
      if (signIn) {
        const { refusal } = await write(signInWith(password), IN_PLACE)
        // A request that didn't get through says so over the screen: the password may be right.
        if (refusal && isUnreachable(refusal)) return
        if (refusal) return setWrong(true)
      }
      // A refusal here is the app's to show: it asks where setup is again.
      const { data, refusal } = await write(api.POST('/api/v1/setup/takeover'), IN_PLACE)
      if (data) onTookOver(data)
      else if (refusal && !isUnreachable(refusal)) onRefused()
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="pt-safe">
      <form id="take-over" onSubmit={submit} className="mx-auto flex min-h-dvh w-full max-w-md flex-col px-5 pt-6">
        {/* As far down as a wizard step's title, under its row of Back and the progress bars (h-9, then mt-8). */}
        <h1 className="mt-17 text-center text-3xl font-bold">{moved ? 'Setup moved to another device' : 'Setup is running on another device'}</h1>
        <div className="mt-8 flex-1 pb-8">
          {signIn ? (
            <>
              <AccountName />
              <p className="mb-6 text-slate-600">Another device took over setup, and this one is signed out. Type the router's admin password to take it back.</p>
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
            </>
          ) : (
            setup && <Holder moved={moved} setup={setup} />
          )}
        </div>
        <div className="pb-safe sticky bottom-0 -mx-5 bg-slate-100/95 px-5 pt-3 pb-5 backdrop-blur">
          <ActionBar
            actions={[{ label: signIn && !password ? 'Take over setup · needs the password' : 'Take over setup', primary: true, leaves: true, disabled: signIn && !password, pending: busy, form: 'take-over' }]}
          />
        </div>
      </form>
    </div>
  )
}

/** Who drives setup now, by the name the appliance lists it by, and what taking over does to it. */
function Holder({ moved, setup }: { moved: boolean; setup: Setup }) {
  const devices = useLive('devices')
  const name = devices?.find((d) => d.id === setup.status.driven_by)?.spec.name ?? 'Another device'
  const signedOut = setup.status.password_saved ? '; that device is signed out' : ''
  return (
    <p className="text-slate-600">
      {name} {moved ? 'took over setup' : 'is setting up the router'}. Take over to carry on here instead{signedOut}.
    </p>
  )
}
