// A device's icon wherever it shows (./icon.ts): its own, or the default for what it likely is or its
// likely system (its `status`), or for a device.
import { Icon } from '../icons/Icon'
import { defaultDeviceIcon, type Likely } from './icon'

export function DeviceIcon({ icon, likely, size, x, y, className }: { icon?: string | null; likely?: Likely | null; size?: number | string; x?: number; y?: number; className?: string }) {
  return <Icon name={icon} fallback={defaultDeviceIcon(likely)} size={size} x={x} y={y} className={className} />
}
