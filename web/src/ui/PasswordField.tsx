// A password as an inline field (docs/design/interaction.md): the value in a borderless input
// inside a white card, with a show/hide icon button inside it, since only Edge offers one of its
// own (Edge's is hidden in index.css, so there are never two). When the appliance refused the
// value, the card outlines red: the state is in the control.
//
// The value shows whole where it can: its text shrinks until it fits the field (`useFitText`).
//
// It starts masked and the icon button toggles it, unless the page decides when it shows by
// passing `shown` and `onShownChange` (the admin password step shows its suggestion).
import { useRef, useState } from 'react'
import { ACCOUNT } from '../api/account'
import { cx } from './cx'
import { useFitText } from './fitText'

export function PasswordField({ label, value, onChange, autoComplete, shown: shownByPage, onShownChange, invalid = false, placeholder }: {
  label: string
  value: string
  onChange: (value: string) => void
  /** `new-password` for a password being chosen, `current-password` for signing in, `off` for another device's. */
  autoComplete: 'new-password' | 'current-password' | 'off'
  /** Whether the value shows, when the page decides; with `onShownChange`, which the icon button calls. */
  shown?: boolean
  onShownChange?: (shown: boolean) => void
  invalid?: boolean
  placeholder?: string
}) {
  const [shownHere, setShownHere] = useState(false)
  const shown = shownByPage ?? shownHere
  const setShown = onShownChange ?? setShownHere
  const input = useRef<HTMLInputElement>(null)
  useFitText(input, value, shown)
  return (
    <div className={cx('flex items-center gap-2 rounded-xl bg-white px-3 shadow-sm ring-2', invalid ? 'ring-red-500' : 'ring-transparent focus-within:ring-blue-500')}>
      <input
        ref={input}
        type={shown ? 'text' : 'password'}
        name="password"
        aria-label={label}
        aria-invalid={invalid}
        autoComplete={autoComplete}
        autoCapitalize="off"
        spellCheck={false}
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
        className="min-h-14 w-full min-w-0 bg-transparent font-mono text-xl font-semibold outline-none placeholder:font-sans placeholder:text-base placeholder:font-normal placeholder:text-slate-400"
      />
      <button type="button" aria-label={shown ? 'Hide password' : 'Show password'} onClick={() => setShown(!shown)} className="shrink-0 p-1 text-slate-400 active:text-slate-600">
        <Eye open={!shown} />
      </button>
    </div>
  )
}

/** The usual eye: open to reveal, struck through to hide. Stroke only, so it stays quiet next to the value. */
export function Eye({ open }: { open: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className="size-6" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z" />
      <circle cx="12" cy="12" r="3" />
      {!open && <path d="M4 4l16 16" />}
    </svg>
  )
}

/**
 * The account's name, hidden, in a form with a password field: a password manager saves and fills in
 * the password for that account (api/account.ts).
 */
export function AccountName() {
  return <input type="text" name="username" autoComplete="username" value={ACCOUNT} readOnly hidden />
}
