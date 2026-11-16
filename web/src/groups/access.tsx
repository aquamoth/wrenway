// What an access group's `status.access` looks like: a coloured dot and a few words, as the appliance
// worked it out, so every client shows the same. Green while nothing stops the group's access, as on
// prototype/daily-phone-ui. Each kind of access the appliance can report has its entry in ACCESS, so a
// new kind fails the build until it has one.
import type { Access, Group } from '../api/client'
import { cx } from '../ui/cx'

const ACCESS: Record<Access, { dot: string; text: string }> = {
  free: { dot: 'bg-emerald-500', text: 'Online' },
  paused: { dot: 'bg-red-500', text: 'Paused' },
}

/** The group's access as its dot alone, such as after the group's name on one of its devices' sheets. */
export function AccessDot({ group }: { group: Group }) {
  const { dot, text } = ACCESS[group.status.access]
  return <span role="img" aria-label={text} className={cx('size-2.5 shrink-0 rounded-full', dot)} />
}

/** The group's access as a dot and its words, such as under its name on the Family tab. */
export function AccessLine({ group }: { group: Group }) {
  const { dot, text } = ACCESS[group.status.access]
  return (
    <span className="flex items-center gap-2 text-sm">
      <span aria-hidden="true" className={cx('size-2.5 shrink-0 rounded-full', dot)} />
      {text}
    </span>
  )
}
