// The pill that says which access group a device is in (docs/design/interaction.md: membership goes
// in a pill): the group's icon and its name, as the appliance has it. `small` is the pill under a
// device in the Network tab's wiring scheme, where a device is no wider than its name.
import { cx } from '../ui/cx'
import { useGroup } from './live'
import { lookOf } from './look'

export function GroupPill({ id, small = false }: { id: string; small?: boolean }) {
  const group = useGroup(id)
  const look = lookOf(id)
  return (
    <span className={cx('shrink-0 rounded-full font-semibold whitespace-nowrap', small ? 'max-w-full truncate px-1.5 py-px text-[10px]' : 'px-2.5 py-0.5 text-xs', look.pill)}>
      <span aria-hidden="true">{look.icon} </span>
      {group?.spec.name ?? id}
    </span>
  )
}
