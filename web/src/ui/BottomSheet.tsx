// A bottom sheet (docs/design/interaction.md): one item's details and actions, sliding up over a
// dimmed backdrop. There is no close ✕: the drag handle, a tap on the backdrop or Esc dismisses
// it. It slides up in 0.3 s and down in 0.2 s, and only the backdrop fades. Edits inside apply as
// they are made, so dismissing never loses anything.
import { useEffect, useState, type ReactNode } from 'react'
import { cx } from './cx'

export function BottomSheet({ open, onClose, label, children }: { open: boolean; onClose: () => void; label: string; children: ReactNode }) {
  const [mounted, setMounted] = useState(open)
  const [shown, setShown] = useState(false)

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
    const gone = setTimeout(() => setMounted(false), 200)
    return () => clearTimeout(gone)
  }, [open])

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onClose])

  if (!mounted) return null
  return (
    <div className="fixed inset-0 z-40" role="dialog" aria-modal="true" aria-label={label}>
      <div onClick={onClose} className={cx('absolute inset-0 bg-black/40 transition-opacity', shown ? 'opacity-100 duration-300' : 'opacity-0 duration-200')} />
      <div className={cx('pb-safe absolute inset-x-0 bottom-0 mx-auto flex max-h-[92dvh] w-full max-w-lg flex-col rounded-t-3xl bg-slate-50 transition-transform', shown ? 'translate-y-0 duration-300 ease-out' : 'translate-y-full duration-200 ease-in')}>
        <button type="button" aria-label="Dismiss" onClick={onClose} className="mx-auto flex h-7 w-20 shrink-0 items-center justify-center">
          <span className="h-1.5 w-10 rounded-full bg-slate-300" />
        </button>
        <div className="overflow-y-auto px-5 pb-8">{children}</div>
      </div>
    </div>
  )
}
