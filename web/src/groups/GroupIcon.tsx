// An access group's icon wherever it shows (its card, pill and sheet, a device's choice of group, the
// network map's marks): its own (`spec.icon`, #223), or its built-in look's (./look.ts).
import { Icon } from '../icons/Icon'
import { useGroup } from './live'
import { lookOf } from './look'

export function GroupIcon({ id, size, x, y, className }: { id: string; size?: number | string; x?: number; y?: number; className?: string }) {
  const group = useGroup(id)
  return <Icon name={group?.spec.icon} fallback={lookOf(id).icon} size={size} x={x} y={y} className={className} />
}
