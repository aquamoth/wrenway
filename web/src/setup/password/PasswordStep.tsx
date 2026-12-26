// The admin password: the root account. Grown from the password step on
// prototype/first-boot-journey. A strong suggestion is shown by default and edited in place, with
// "New password" and "Copy" under the field. A password of the owner's own is masked, unless they
// pressed show since they began typing it; "New password" shows a fresh suggestion again. It is a
// real `new-password` field with a hidden `root` username, inside a form that Next submits, so a
// password manager offers to save the right thing. This build has no "Set up with an AI agent"
// offer, and no QR code: that belongs to the laptop layout, which isn't reviewed yet; it is to show
// only while the password does.
//
// Saving the password creates the root account and signs this browser in. Coming back here once
// it is saved, the field starts empty: the appliance keeps only a hash, so it can't show the
// password again. Next then moves on and keeps it, or saves a new one typed or suggested here.
//
// Saving it sends this browser's time zone too, without asking: the appliance tells the time of day
// in it from then on, so schedules run on the clocks at home. One the appliance doesn't know never
// holds the password back: it is saved without, and setup's last step asks for the time zone.
import { useState, type FormEvent } from 'react'
import { changePassword } from '../../api/account'
import { api, isUnreachable } from '../../api/client'
import { useUnreachable } from '../../api/reach'
import { IN_PLACE, write } from '../../api/write'
import { AccountName, PasswordField } from '../../ui/PasswordField'
import { StepActions, type StepProps } from '../step'
import { suggestPassword } from './suggest'

/** The fewest characters the appliance takes for a password. */
const MIN_LENGTH = 12

/** This browser's time zone, by its IANA name, such as `America/New_York`. */
const browserTimeZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone

/** Saves the password, with the time zone when the appliance knows it. */
async function save(password: string) {
  const post = (time_zone?: string) => write(api.POST('/api/v1/accounts', { body: { spec: { password, time_zone } } }), IN_PLACE)
  const written = await post(browserTimeZone())
  return written.refusal?.code === 'unknown_time_zone' ? post() : written
}

export function PasswordStep({ setup, next }: StepProps) {
  const saved = setup.status.password_saved
  const [value, setValue] = useState(() => (saved ? '' : suggestPassword()))
  const [refused, setRefused] = useState(false)
  const [copied, setCopied] = useState(false)
  const [busy, setBusy] = useState(false)
  const unreachable = useUnreachable()
  // A suggestion shows; a password of the owner's own is masked as soon as they type, paste or
  // clear, so nobody reads it over their shoulder. Pressing show or hide once it is their own is a
  // choice that stands until the next suggestion.
  const [suggested, setSuggested] = useState(!saved)
  const [shown, setShown] = useState(!saved)
  const [chosen, setChosen] = useState(false)
  const show = (visible: boolean) => {
    setShown(visible)
    if (!suggested) setChosen(true)
  }
  const change = (password: string) => {
    setValue(password)
    setRefused(false)
    setCopied(false)
  }
  const type = (password: string) => {
    change(password)
    setSuggested(false)
    if (!chosen) setShown(false)
  }
  const suggest = () => {
    change(suggestPassword())
    setSuggested(true)
    setShown(true)
    setChosen(false)
  }
  // Counted as characters, as the appliance counts them, not as UTF-16 units.
  const long = [...value].length >= MIN_LENGTH
  const ready = long || (saved && value === '')

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    // Enter in the field sends the form too: never while the router can't be reached.
    if (!ready || busy || unreachable) return
    setBusy(true)
    try {
      if (value) {
        // The field outlined red says the appliance refused the password; the client's words for a
        // request that didn't get through go over the screen, since they are not about the password.
        const { refusal } = await (saved ? write(changePassword(value), IN_PLACE) : save(value))
        if (refusal && isUnreachable(refusal)) return
        if (refusal) return setRefused(true)
      }
      await next()
    } finally {
      setBusy(false)
    }
  }

  return (
    <form id="password" onSubmit={submit}>
      <AccountName />
      <p className="text-slate-600">This is the router's admin password. You need it to change any setting, on every phone or computer you manage the router from.</p>
      <p className="mt-2 font-semibold text-slate-900">Save it in your password manager, or write it down and keep it somewhere safe.</p>
      <div className="mt-6">
        <PasswordField
          label="Admin password"
          value={value}
          onChange={type}
          autoComplete="new-password"
          shown={shown}
          onShownChange={show}
          invalid={refused}
          placeholder={saved ? 'Saved. Type a new one to change it.' : undefined}
        />
        <div className="mt-2 flex justify-between">
          <button type="button" onClick={suggest} className={textButton}>
            <span aria-hidden="true">🎲 </span>New password
          </button>
          {/* Offered only where the browser can copy. */}
          {navigator.clipboard && (
            <button
              type="button"
              disabled={!value}
              onClick={() => navigator.clipboard.writeText(value).then(() => setCopied(true), () => setCopied(false))}
              className={textButton}
            >
              <span aria-hidden="true">{copied ? '✓ ' : '⧉ '}</span>
              {copied ? 'Copied' : 'Copy'}
            </button>
          )}
        </div>
      </div>
      <StepActions actions={[{ label: ready ? 'Next' : `Next · needs ${MIN_LENGTH} characters`, primary: true, leaves: true, disabled: !ready, pending: busy, form: 'password' }]} />
    </form>
  )
}

const textButton = 'min-h-10 rounded-lg px-2 text-sm font-semibold text-blue-600 active:bg-blue-50 disabled:opacity-40'
