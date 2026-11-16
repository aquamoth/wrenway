// What an access group's `status.access` looks like: a coloured dot and a few words, as the appliance
// worked it out, so every client shows the same. Green while nothing stops the group's access, amber
// while a schedule turns its internet off and red while it is paused, as on prototype/daily-phone-ui. Each kind of access the
// appliance can report has its entry in ACCESS, so a new kind fails the build until it has one. After
// the words comes the schedule's block: until when it runs, or when the next one starts.
import type { Access, Block, Group } from '../api/client'
import { useSchedules } from '../schedules/live'
import { when } from '../schedules/words'
import { cx } from '../ui/cx'

const ACCESS: Record<Access, { dot: string; text: string }> = {
  free: { dot: 'bg-emerald-500', text: 'Online' },
  limited: { dot: 'bg-amber-500', text: 'Internet off' },
  paused: { dot: 'bg-red-500', text: 'Paused' },
}

/** The group's access as its dot alone, such as on the choice of a group whose access is stopped. */
export function AccessDot({ group }: { group: Group }) {
  const { dot, text } = ACCESS[group.status.access]
  return <span role="img" aria-label={text} className={cx('size-2.5 shrink-0 rounded-full', dot)} />
}

/** The group's access as a dot and its words, such as under its name on the Family tab. */
export function AccessLine({ group }: { group: Group }) {
  const schedules = useSchedules()
  const { dot, text } = ACCESS[group.status.access]
  const name = (block: Block) => schedules?.find((s) => s.id === block.schedule)?.spec.name ?? 'Schedule'
  const { access, limited_by: limitedBy, next_block: next } = group.status
  const block =
    access === 'limited' && limitedBy ? `${name(limitedBy)} until ${when(limitedBy.end)}`
    : access === 'free' && next ? `${name(next)} ${when(next.start)}`
    : null
  return (
    <span className="flex items-center gap-2 text-sm">
      <span aria-hidden="true" className={cx('size-2.5 shrink-0 rounded-full', dot)} />
      {block ? `${text} · ${block}` : text}
    </span>
  )
}
