import { cx } from '../../ui/cx'

/** A check page row's own box: every row is at least as tall, so the page lines up. */
export const row = 'flex min-h-14 w-full items-center gap-3 py-2 text-left'

/** A check page row's icon, name and status line, in the colour of its state. */
export function RowContent({ icon, name, status, color }: { icon: string; name: string; status: string; color: string }) {
  return (
    <>
      <span className="w-8 text-center text-2xl" aria-hidden="true">{icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block font-medium">{name}</span>
        <span className={cx('block text-sm', color)}>{status}</span>
      </span>
    </>
  )
}
