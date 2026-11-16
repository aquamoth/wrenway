// A password as an inline field (docs/design/interaction.md): the value in a borderless input
// inside a white card, with a show/hide icon button inside it, since only Edge offers one of its
// own (Edge's is hidden in index.css, so there are never two). When the appliance refused the
// value, the card outlines red: the state is in the control.
//
// The value shows whole where it can: its text shrinks, from 20 px down to 13 px, until it fits
// the field, so the longest suggested password can be read off a narrow phone. Only a longer one,
// typed by hand, scrolls in the field.
import { useLayoutEffect, useRef, useState } from 'react'
import { cx } from './cx'

export function PasswordField({ label, value, onChange, autoComplete, shownAtFirst = false, invalid = false, placeholder }: {
  label: string
  value: string
  onChange: (value: string) => void
  /** `new-password` for a password being chosen, `current-password` for signing in. */
  autoComplete: 'new-password' | 'current-password'
  shownAtFirst?: boolean
  invalid?: boolean
  placeholder?: string
}) {
  const [shown, setShown] = useState(shownAtFirst)
  const input = useRef<HTMLInputElement>(null)
  useLayoutEffect(() => {
    const fit = () => {
      const field = input.current
      if (!field) return
      field.style.fontSize = ''
      if (!field.value) return
      for (let size = 20; size >= 13; size--) {
        field.style.fontSize = `${size}px`
        if (field.scrollWidth <= field.clientWidth) break
      }
    }
    fit()
    window.addEventListener('resize', fit)
    return () => window.removeEventListener('resize', fit)
  }, [value, shown])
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
function Eye({ open }: { open: boolean }) {
  return (
    <svg viewBox="0 0 24 24" className="size-6" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z" />
      <circle cx="12" cy="12" r="3" />
      {!open && <path d="M4 4l16 16" />}
    </svg>
  )
}
