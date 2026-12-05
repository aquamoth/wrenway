// A bottom sheet (docs/design/interaction.md): one item's details and actions, sliding up over a
// dimmed backdrop. There is no close ✕: the drag handle, a tap on the backdrop or Esc dismisses
// it. It slides up in 0.3 s and down in 0.2 s, and only the backdrop fades. Edits inside apply as
// they are made, so dismissing never loses anything.
//
// Its actions, if it has any, are in an action bar pinned under its content. An action that leaves
// dismisses the sheet, and takes effect once the sheet has slid away, so nothing changes under the
// slide. Controls of its own that must never move, such as a switch's Trust and Check settings side
// by side (`bar`), are pinned there too, above the action bar.
//
// Sheets can stack, such as a device opened from its group's sheet: Esc dismisses only the top one.
// One sheet can also switch to another in its place, as following a cable on the Network tab does
// (#172): inside `SwitchedSheet` a sheet is drawn up at once, with no slide.
import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react'
import { ActionBar, type Action } from './ActionBar'
import { cx } from './cx'

/** How long the sheet takes to slide away, in milliseconds. */
export const SLIDE_AWAY = 200

/** Whether a sheet takes the place of one already up, and so is drawn up at once rather than sliding up. */
export const SwitchedSheet = createContext(false)

export function BottomSheet({ open, onClose, label, actions, bar, children }: { open: boolean; onClose: () => void; label: string; actions?: Action[]; bar?: ReactNode; children: ReactNode }) {
  const [mounted, setMounted] = useState(open)
  const switched = useContext(SwitchedSheet)
  const [shown, setShown] = useState(switched && open)
  const dialog = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (open) {
      setMounted(true)
      // Two frames: the sheet is first drawn below the screen, then slides up.
      let second = 0
      const first = requestAnimationFrame(() => (second = requestAnimationFrame(() => setShown(true))))
      return () => {
        cancelAnimationFrame(first)
        cancelAnimationFrame(second)
      }
    }
    setShown(false)
    const gone = setTimeout(() => setMounted(false), SLIDE_AWAY)
    return () => clearTimeout(gone)
  }, [open])

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      // Only the top sheet: the last open one in the page.
      const top = [...document.querySelectorAll('[role="dialog"][data-open]')].at(-1)
      if (e.key === 'Escape' && top === dialog.current) onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onClose])

  const leave = (action: Action) => {
    onClose()
    const act = action.onClick
    if (act) setTimeout(() => void act(), SLIDE_AWAY)
  }

  if (!mounted) return null
  return (
    <div ref={dialog} className="fixed inset-0 z-40" role="dialog" aria-modal="true" aria-label={label} data-open={open || undefined}>
      <div onClick={onClose} className={cx('absolute inset-0 bg-black/40 transition-opacity', shown ? 'opacity-100 duration-300' : 'opacity-0 duration-200')} />
      <div className={cx('pb-safe absolute inset-x-0 bottom-0 mx-auto flex max-h-[92dvh] w-full max-w-lg flex-col rounded-t-3xl bg-slate-50 transition-transform', shown ? 'translate-y-0 duration-300 ease-out' : 'translate-y-full duration-200 ease-in')}>
        <button type="button" aria-label="Dismiss" onClick={onClose} className="mx-auto flex h-7 w-20 shrink-0 items-center justify-center">
          <span className="h-1.5 w-10 rounded-full bg-slate-300" />
        </button>
        <div className={cx('overflow-y-auto px-5', actions || bar ? 'pb-4' : 'pb-8')}>{children}</div>
        {(actions || bar) && (
          <div className="flex flex-col gap-2 px-5 pt-2 pb-6">
            {bar}
            {/* One that leaves and sends nothing, such as Done, stays local once it dismisses the sheet. */}
            {actions && <ActionBar actions={actions.map((a) => (a.leaves ? { ...a, local: a.local || !a.onClick, onClick: () => leave(a) } : a))} />}
          </div>
        )}
      </div>
    </div>
  )
}
