// Why the appliance refused a change this page asked for, in the appliance's own words, as its
// refusal's `message` has them: a control that makes a change at once (a pause button, a group's
// choice) has no room of its own for a sentence, so the words go over the screen, as the confirm
// window's banner does. It is a strip over the bottom of the screen, over any open sheet too, and
// takes no room: nothing under it moves when it comes or goes, and taps go through it. It goes by
// itself after a few seconds, and the next refusal takes its place. The control itself keeps the
// state the appliance has (docs/design/interaction.md: state lives in the control).
import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'

/** How long a refusal stays on screen, in milliseconds. */
const SHOWN_FOR = 6_000

/**
 * A refusal to show, and `refuse(message)`, which shows one. Put `note` anywhere in the component:
 * it is drawn over the whole screen.
 */
export function useRefusal(): { note: ReactNode; refuse: (message: string) => void } {
  const [message, setMessage] = useState<string | null>(null)
  // Each refusal is shown for its own few seconds, even when its words are the same as the last.
  const [shown, setShown] = useState(0)
  useEffect(() => {
    if (message === null) return
    const gone = setTimeout(() => setMessage(null), SHOWN_FOR)
    return () => clearTimeout(gone)
  }, [message, shown])
  const refuse = useCallback((words: string) => {
    setMessage(words)
    setShown((n) => n + 1)
  }, [])
  const note =
    message === null
      ? null
      : createPortal(
          <div role="alert" className="pb-safe pointer-events-none fixed inset-x-0 bottom-0 z-50 px-4">
            <p className="mx-auto mb-4 max-w-lg rounded-2xl border border-red-300 bg-red-50 px-4 py-3 text-sm text-red-950 shadow-lg">{message}</p>
          </div>,
          document.body,
        )
  return { note, refuse }
}
