// A bottom sheet (docs/design/interaction.md): one item's details and actions, sliding up over a
// dimmed backdrop. There is no close ✕: the drag handle, a tap on the backdrop or Esc dismisses
// it, and so does the browser's Back (back.ts). It slides up in 0.3 s and down in 0.2 s, and only the backdrop fades. Edits inside apply as
// they are made, so dismissing never loses anything.
//
// Its actions, if it has any, are in an action bar pinned under its content. An action that leaves
// dismisses the sheet, and takes effect once the sheet has slid away, so nothing changes under the
// slide. Controls of its own that must never move, such as a switch's Trust and Check settings side
// by side (`bar`), are pinned there too, above the action bar.
//
// While it is open, content that grows or shrinks, such as a switch's once the router has adopted it,
// slides the sheet to its new height rather than jumping there (#364).
//
// One that holds charts is wider on a computer (`wide`, #386).
//
// Sheets can stack, such as a device opened from its group's sheet: Esc dismisses only the top one, and
// none while a confirmation dialog is open over it (ConfirmDialog), whose Esc is Cancel.
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { ActionBar, type Action } from './ActionBar'
import { useBackCloses } from './back'
import { cx } from './cx'

/** How long the sheet takes to slide away, in milliseconds. */
export const SLIDE_AWAY = 200

export function BottomSheet({ open, onClose, label, actions, bar, wide = false, children }: { open: boolean; onClose: () => void; label: string; actions?: Action[]; bar?: ReactNode; wide?: boolean; children: ReactNode }) {
  const [mounted, setMounted] = useState(open)
  const [shown, setShown] = useState(false)
  const dialog = useRef<HTMLDivElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  useBackCloses(open, onClose)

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
      // Only the top sheet: the last open one in the page, unless a confirmation dialog is over it.
      const top = [...document.querySelectorAll('[aria-modal="true"][data-open]')].at(-1)
      if (e.key === 'Escape' && top === dialog.current) onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onClose])

  // Its bottom edge stays where it is, so what moves is everything above what changed: it starts from
  // where it was, and slides.
  useLayoutEffect(() => {
    const sheet = panel.current
    if (!sheet || !shown) return
    let height = sheet.offsetHeight
    const observer = new ResizeObserver(() => {
      const grown = sheet.offsetHeight - height
      height = sheet.offsetHeight
      if (grown && !matchMedia('(prefers-reduced-motion: reduce)').matches) sheet.animate({ transform: [`translateY(${grown}px)`, 'none'] }, { duration: 200, easing: 'ease-out' })
    })
    observer.observe(sheet)
    return () => observer.disconnect()
  }, [shown])

  const leave = (action: Action) => dismissThen(onClose, action.onClick)

  if (!mounted) return null
  return (
    <div ref={dialog} className="fixed inset-0 z-40" role="dialog" aria-modal="true" aria-label={label} data-open={open || undefined}>
      <div onClick={onClose} className={cx('absolute inset-0 bg-black/40 transition-opacity', shown ? 'opacity-100 duration-300' : 'opacity-0 duration-200')} />
      {/* Its own colour goes on under it (`after`), for while it slides down to a lower height. */}
      <div ref={panel} className={cx('pb-safe absolute inset-x-0 bottom-0 mx-auto @container flex max-h-[92dvh] w-full flex-col rounded-t-3xl bg-slate-50 transition-transform after:absolute after:inset-x-0 after:top-full after:h-dvh after:bg-slate-50', wide ? 'max-w-3xl' : 'max-w-lg', shown ? 'translate-y-0 duration-300 ease-out' : 'translate-y-full duration-200 ease-in')}>
        <button type="button" aria-label="Dismiss" onClick={onClose} className="mx-auto flex h-7 w-20 shrink-0 items-center justify-center">
          <span className="h-1.5 w-10 rounded-full bg-slate-300" />
        </button>
        {/* As wide as the sheet whether it scrolls or not: a scrollbar that takes room takes it from the padding, so nothing moves as it comes and goes (#364). */}
        <div className="overflow-x-hidden overflow-y-auto">
          <div className={cx('w-[100cqw] px-5', actions || bar ? 'pb-4' : 'pb-8')}>{children}</div>
        </div>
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

/** Dismisses a sheet with `onClose`, then does `act` once it has slid away, so nothing changes under the slide. */
export function dismissThen(onClose: () => void, act?: () => unknown) {
  onClose()
  if (act) setTimeout(() => void act(), SLIDE_AWAY)
}
