// A confirmation dialog (docs/design/interaction.md): the one "are you sure?" moment before an action
// that takes away what the owner set up, such as Forget (#178). It opens over the page or the sheet
// the action is on, without moving or replacing anything there: a card in the middle of the screen,
// over a dimmed backdrop, with its question as the title ("Forget tablet?"), a short text on what
// happens next, and its own action bar, the action in red and Cancel under it.
//
// One that has to know which of two is the case has the `other` answer too, between them ("No, I corrected
// the map").
//
// Cancel, a tap on the backdrop, Esc and the browser's Back (back.ts) each leave everything as it was. The action is grayed out
// while the router can't be reached, as every action that sends is (ui/send.ts). It is drawn into
// the page's body, so a sheet's slide can't move it, and it is on top of the sheets for Esc.
import { useEffect, useId, useRef, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { ActionBar } from './ActionBar'
import { useBackCloses } from './back'

export function ConfirmDialog({ open, title, children, action, onConfirm, other, onCancel }: {
  open: boolean
  /** The question, naming what it acts on. */
  title: string
  /** What happens next, in a few plain sentences. */
  children: ReactNode
  /** The action's label, a verb ("Forget"). */
  action: string
  onConfirm: () => void | Promise<unknown>
  /** The other answer to the question. */
  other?: { label: string; onClick: () => void | Promise<unknown> }
  onCancel: () => void
}) {
  const dialog = useRef<HTMLDivElement>(null)
  const titleId = useId()
  const textId = useId()
  useBackCloses(open, onCancel)

  // The latest Cancel, so that drawing the page again neither moves the focus nor misses a key.
  const cancel = useRef(onCancel)
  useEffect(() => {
    cancel.current = onCancel
  })

  useEffect(() => {
    if (!open) return
    // Focus moves into it, so a screen reader reads the question and the keyboard reaches its buttons.
    dialog.current?.focus()
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') cancel.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open])

  if (!open) return null
  return createPortal(
    <div
      ref={dialog}
      tabIndex={-1}
      role="alertdialog"
      aria-modal="true"
      aria-labelledby={titleId}
      aria-describedby={textId}
      data-open
      className="fixed inset-0 z-50 flex items-center justify-center px-4 outline-none transition-opacity duration-150 starting:opacity-0"
    >
      <div onClick={onCancel} className="absolute inset-0 bg-black/40" />
      <div className="relative w-full max-w-sm rounded-3xl bg-white p-6 shadow-xl">
        <h2 id={titleId} className="text-lg font-bold break-words">
          {title}
        </h2>
        <div id={textId} className="mt-2 text-slate-600">
          {children}
        </div>
        <div className="mt-6">
          <ActionBar
            actions={[
              { label: action, primary: true, tone: 'danger', onClick: onConfirm },
              ...(other ? [other] : []),
              { label: 'Cancel', leaves: true, local: true, onClick: onCancel },
            ]}
          />
        </div>
      </div>
    </div>,
    document.body,
  )
}
