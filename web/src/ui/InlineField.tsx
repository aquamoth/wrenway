// An inline field (docs/design/interaction.md): a value in a borderless input inside a white card,
// edited where it stands. There is no edit mode and no Save: it saves as you type, a moment after
// the last key, and at once when you leave the field. While you type, it shows your text, not the
// appliance's. When saving fails, the card outlines red; the state is in the control.
//
// A `secret` (the Wi-Fi password) is a value the owner reads and shares, not one to sign in with:
// it is shown at first, with a show/hide icon button inside the card, kept exactly as typed (a
// space in it is part of it), shrunk to fit the field where it can, as the admin password is, and
// marked for password managers to ignore.
//
// While the page can't reach the router it is read-only, with "Can't reach the router" as its
// tooltip and accessible description (ui/send.ts): an edit would have nowhere to go.
import { useCallback, useEffect, useRef, useState } from 'react'
import { cx } from './cx'
import { useFitText } from './fitText'
import { Eye } from './PasswordField'
import { blocked, useSend } from './send'

export function InlineField({ label, value, save, maxLength, className, secret = false, optional = false, inputMode }: {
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
  /** The keyboard a phone shows for it, such as `numeric` for a number. */
  inputMode?: 'numeric' | 'decimal'
}) {
  const { hint } = useSend()
  const [draft, setDraft] = useState(value)
  const [failed, setFailed] = useState(false)
  const [shown, setShown] = useState(true)
  const editing = useRef(false)
  const input = useRef<HTMLInputElement>(null)
  useFitText(secret ? input : NO_FIELD, draft, shown)
  const pending = useRef<string | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const latest = useRef({ value, save, secret, optional })
  latest.current = { value, save, secret, optional }

  // Follow the appliance's value, unless the person is typing.
  useEffect(() => {
    if (!editing.current) setDraft(value)
  }, [value])

  const flush = useCallback(() => {
    clearTimeout(timer.current)
    const typed = pending.current
    const next = latest.current.secret ? typed : typed?.trim()
    pending.current = null
    if (next == null || next === latest.current.value || !(next.trim() || latest.current.optional)) return
    latest.current.save(next).then((ok) => setFailed(!ok), () => setFailed(true))
  }, [])

  // A sheet dismissed in the middle of typing still saves.
  useEffect(() => flush, [flush])

  return (
    <div className={cx('flex items-center gap-2 rounded-xl bg-white px-3 shadow-sm inset-ring-2', failed ? 'inset-ring-red-500' : 'inset-ring-transparent focus-within:inset-ring-blue-500', className)}>
      <input
        ref={input}
        aria-label={label}
        aria-invalid={failed}
        readOnly={!!hint}
        {...blocked(hint)}
        type={secret && !shown ? 'password' : 'text'}
        value={draft}
        maxLength={maxLength}
        inputMode={inputMode}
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
          timer.current = setTimeout(flush, 400)
        }}
        onBlur={() => {
          editing.current = false
          flush()
          // An empty field isn't a value: show the appliance's again.
          if (!draft.trim() && !optional) setDraft(latest.current.value)
        }}
        onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        className={cx('min-h-12 w-full min-w-0 bg-transparent text-xl font-semibold outline-none', secret && 'font-mono', hint && 'cursor-not-allowed text-slate-400')}
      />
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
