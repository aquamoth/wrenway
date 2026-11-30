// The Home tab's two kinds of button: a card, a row that opens something, and a tile, a square for a
// daily job, as on variant A of prototype/daily-phone-ui.
import type { ReactNode } from 'react'
import { cx } from '../../ui/cx'

/** A card that opens something: a row of its contents, and a chevron. Amber when it needs attention. */
export function Card({ className, attention = false, onClick, children }: { className?: string; attention?: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cx('flex w-full items-center gap-4 rounded-2xl p-4 text-left shadow-sm', attention ? 'border border-amber-200 bg-amber-50 active:bg-amber-100' : 'bg-white active:bg-slate-50', className)}
    >
      {children}
      <span className="text-slate-400" aria-hidden="true">›</span>
    </button>
  )
}

/** A square tile for a daily job: an icon and a word or two. */
export function Tile({ icon, label, onClick }: { icon: string; label: string; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="flex aspect-[4/3] flex-col items-center justify-center gap-1 rounded-2xl bg-white shadow-sm active:bg-slate-50">
      <span className="text-3xl" aria-hidden="true">{icon}</span>
      <span className="text-sm font-semibold">{label}</span>
    </button>
  )
}
