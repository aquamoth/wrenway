// The sign that a control's request is pending, drawn inside the control, after its label, in the
// label's colour and size: a ring with a gap, turning. With reduced motion it stands still.
import { cx } from './cx'

export function Spinner({ className }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      data-spinner
      className={cx('inline-block size-[1em] shrink-0 rounded-full border-2 border-current border-r-transparent align-[-0.125em] motion-safe:animate-spin', className)}
    />
  )
}
