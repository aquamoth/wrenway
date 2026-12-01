// A note that goes by itself, such as a refusal or a confirm window's outcome: it stays for a few
// seconds, then fades out, and is gone. Whoever is reading it keeps it (WCAG 2.2.1, Timing
// Adjustable, as Material's snackbar and Carbon's toast do): its time stops while the pointer is over
// it or it has keyboard focus, and runs on, with what it had left, once neither is so, never less
// than a moment so it doesn't vanish under the reader's eyes. A tap or a click dismisses it at once.
// When the device asks for reduced motion, it doesn't fade: it is gone at once (docs/design/
// interaction.md, Motion and focus).
//
// It draws a button, for the tap and the keyboard focus; give it a `key` per note, so each new note
// has its own time.
import { useEffect, useRef, useState, type ReactNode } from 'react'
import { cx } from './cx'

/** How long the fade-out takes, in milliseconds. */
const FADE = 300
/** The least time a note has left once the reader lets it go, in milliseconds. */
const AT_LEAST = 1_500

export function Lingering({ shownFor, onGone, className, children }: { shownFor: number; onGone: () => void; className?: string; children: ReactNode }) {
  const [hovered, setHovered] = useState(false)
  const [focused, setFocused] = useState(false)
  const [fading, setFading] = useState(false)
  const left = useRef(shownFor)
  const held = hovered || focused
  // The latest `onGone`, so a parent's new function doesn't restart the time.
  const gone = useRef(onGone)
  gone.current = onGone

  useEffect(() => {
    if (held) {
      setFading(false)
      return
    }
    if (fading) {
      const t = setTimeout(() => gone.current(), FADE)
      return () => clearTimeout(t)
    }
    const from = Date.now()
    const t = setTimeout(() => {
      if (matchMedia('(prefers-reduced-motion: reduce)').matches) gone.current()
      else setFading(true)
    }, left.current)
    return () => {
      clearTimeout(t)
      left.current = Math.max(AT_LEAST, left.current - (Date.now() - from))
    }
  }, [held, fading])

  return (
    <button
      type="button"
      onClick={() => gone.current()}
      onPointerEnter={(e) => e.pointerType !== 'touch' && setHovered(true)}
      onPointerLeave={(e) => e.pointerType !== 'touch' && setHovered(false)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
      className={cx('pointer-events-auto block text-left transition-opacity duration-300', fading ? 'opacity-0' : 'opacity-100', className)}
    >
      {children}
    </button>
  )
}
