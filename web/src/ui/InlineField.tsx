// An inline field (docs/design/interaction.md): a value in a borderless input inside a white card,
// edited where it stands. There is no edit mode and no Save: it saves as you type, a moment after
// the last key, and at once when you leave the field. While you type, it shows your text, not the
// appliance's. When saving fails, the card outlines red; the state is in the control.
import { useCallback, useEffect, useRef, useState } from 'react'
import { cx } from './cx'

export function InlineField({ label, value, save, maxLength, className }: {
  label: string
  /** The appliance's value. */
  value: string
  /** Saves a new, non-empty value; resolves `false` when the appliance refused it. */
  save: (value: string) => Promise<boolean>
  maxLength?: number
  className?: string
}) {
  const [draft, setDraft] = useState(value)
  const [failed, setFailed] = useState(false)
  const editing = useRef(false)
  const pending = useRef<string | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const latest = useRef({ value, save })
  latest.current = { value, save }

  // Follow the appliance's value, unless the person is typing.
  useEffect(() => {
    if (!editing.current) setDraft(value)
  }, [value])

  const flush = useCallback(() => {
    clearTimeout(timer.current)
    const next = pending.current?.trim()
    pending.current = null
    if (!next || next === latest.current.value) return
    latest.current.save(next).then((ok) => setFailed(!ok), () => setFailed(true))
  }, [])

  // A sheet dismissed in the middle of typing still saves.
  useEffect(() => flush, [flush])

  return (
    <div className={cx('rounded-xl bg-white px-3 shadow-sm ring-2', failed ? 'ring-red-500' : 'ring-transparent focus-within:ring-blue-500', className)}>
      <input
        aria-label={label}
        value={draft}
        maxLength={maxLength}
        autoComplete="off"
        spellCheck={false}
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
          // An empty field isn't a name: show the appliance's again.
          if (!draft.trim()) setDraft(latest.current.value)
        }}
        onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        className="min-h-12 w-full bg-transparent text-xl font-semibold outline-none"
      />
    </div>
  )
}
