// An inline field (docs/design/interaction.md): a value in a borderless input inside a white card,
// edited where it stands. There is no edit mode and no Save: it saves as you type, a moment after
// the last key, and at once when you leave the field; one that is `whole` saves only then, for a value
// that would do harm half typed. While you type, it shows your text, not the appliance's. When saving fails, the card outlines red; the state is in the control.
//
// A `secret` (the Wi-Fi password) is a value the owner reads and shares, not one to sign in with:
// it is shown at first, with a show/hide icon button inside the card, kept exactly as typed (a
// space in it is part of it), shrunk to fit the field where it can, as the admin password is, and
// marked for password managers to ignore.
//
// While the page can't reach the router it is read-only, with "Can't reach the router" as its
// tooltip and accessible description (ui/send.ts): an edit would have nowhere to go.
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { cx } from './cx'
import { useFitText } from './fitText'
import { Eye } from './PasswordField'
import { blocked, useSend } from './send'

export function InlineField({ label, value, save, maxLength, className, secret = false, optional = false, whole = false, inputMode, placeholder, prefix, unit }: {
  label: string
  /** The appliance's value. */
  value: string
  /** Saves a new value, never an empty one unless `optional`; resolves `false` when the appliance refused it. */
  save: (value: string) => Promise<boolean>
  maxLength?: number
  className?: string
  secret?: boolean
  /** Empty is a value too, and is saved. */
  optional?: boolean
  /** Saved only once the owner leaves the field, presses Enter or dismisses the sheet, never while they type. */
  whole?: boolean
  /** The keyboard a phone shows for it, such as `numeric` for a number. */
  inputMode?: 'numeric' | 'decimal'
  /** What it says while it is empty, for one that is `optional`. */
  placeholder?: string
  /** What its value always starts with, shown before it and never typed, such as a network's part of an address. */
  prefix?: string
  /** What its number counts, shown after it. */
  unit?: string
}) {
  const { hint } = useSend()
  const id = useId()
  const [draft, setDraft] = useState(value)
  const [failed, setFailed] = useState(false)
  const [shown, setShown] = useState(true)
  const editing = useRef(false)
  const input = useRef<HTMLInputElement>(null)
  useFitText(secret ? input : NO_FIELD, draft, shown)
  /** Typed, and not sent yet. */
  const pending = useRef<string | null>(null)
  /** Sent as it is saved, and not accepted yet, or refused; `null` once nothing is. */
  const sent = useRef<string | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const latest = useRef({ value, save, secret, optional })
  latest.current = { value, save, secret, optional }

  // Follow the appliance's value, unless the person is typing.
  useEffect(() => {
    if (editing.current) return
    sent.current = null
    setDraft(value)
  }, [value])

  const flush = useCallback(() => {
    clearTimeout(timer.current)
    const typed = pending.current
    if (typed === null) return
    pending.current = null
    const { value, save, secret, optional } = latest.current
    const next = secret ? typed : typed.trim()
    const saves = next !== value && (next.trim() !== '' || optional)
    sent.current = saves ? next : null
    if (!saves) return
    const answered = (ok: boolean) => {
      setFailed(!ok)
      if (ok && sent.current === next) sent.current = null
    }
    save(next).then(answered, () => answered(false))
  }, [])

  // A sheet dismissed in the middle of typing still saves.
  useEffect(() => flush, [flush])

  return (
    <div className={cx('flex items-center rounded-xl bg-white px-3 shadow-sm inset-ring-2', failed ? 'inset-ring-red-500' : 'inset-ring-transparent focus-within:inset-ring-blue-500', !prefix && 'gap-2', className)}>
      {prefix && <label htmlFor={id} className="shrink-0 text-xl font-semibold text-slate-400">{prefix}</label>}
      <input
        id={id}
        ref={input}
        aria-label={label}
        aria-invalid={failed}
        readOnly={!!hint}
        {...blocked(hint)}
        type={secret && !shown ? 'password' : 'text'}
        value={draft}
        maxLength={maxLength}
        inputMode={inputMode}
        placeholder={placeholder}
        autoComplete="off"
        autoCapitalize={secret ? 'off' : undefined}
        spellCheck={false}
        {...(secret ? IGNORED_BY_PASSWORD_MANAGERS : {})}
        onFocus={() => (editing.current = true)}
        onChange={(e) => {
          setDraft(e.target.value)
          setFailed(false)
          pending.current = e.target.value
          clearTimeout(timer.current)
          if (!whole) timer.current = setTimeout(flush, 400)
        }}
        onBlur={() => {
          editing.current = false
          flush()
          // As it is saved, or was refused; else the appliance's, which may be another since, also in
          // place of an empty field, which isn't a value.
          setDraft(sent.current ?? latest.current.value)
        }}
        onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        className={cx('min-h-12 w-full min-w-0 bg-transparent text-xl font-semibold outline-none placeholder:font-normal placeholder:text-slate-400', secret && 'font-mono', hint && 'cursor-not-allowed text-slate-400')}
      />
      {unit && <span className="shrink-0 text-sm text-slate-500">{unit}</span>}
      {secret && (
        <button type="button" aria-label={shown ? `Hide ${label}` : `Show ${label}`} onClick={() => setShown(!shown)} className="shrink-0 p-1 text-slate-400 active:text-slate-600">
          <Eye open={!shown} />
        </button>
      )}
    </div>
  )
}

/** What the common password managers read as "not a password to save or fill in". */
const IGNORED_BY_PASSWORD_MANAGERS = { 'data-1p-ignore': true, 'data-lpignore': 'true', 'data-bwignore': true, 'data-form-type': 'other' }

/** No field to fit: a name keeps its size. */
const NO_FIELD = { current: null }
