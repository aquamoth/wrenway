import { cx } from '../../ui/cx'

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
