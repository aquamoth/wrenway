// The pill that says which access group a device is in (docs/design/interaction.md: membership goes
// in a pill): the group's icon and its name, as the appliance has it.
import { cx } from '../ui/cx'
import { useGroup } from './live'
import { lookOf } from './look'

export function GroupPill({ id }: { id: string }) {
  const group = useGroup(id)
  const look = lookOf(id)
  return (
    <span className={cx('shrink-0 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap', look.pill)}>
      <span aria-hidden="true">{look.icon} </span>
      {group?.spec.name ?? id}
    </span>
  )
}
