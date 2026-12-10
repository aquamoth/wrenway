// A device's icon wherever it shows (./icon.ts): its own, or the default for a device.
import { Icon } from '../icons/Icon'
import { DEVICE_ICON } from './icon'

export function DeviceIcon({ icon, size, x, y, className }: { icon?: string | null; size?: number | string; x?: number; y?: number; className?: string }) {
  return <Icon name={icon} fallback={DEVICE_ICON} size={size} x={x} y={y} className={className} />
}
