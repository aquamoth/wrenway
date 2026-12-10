// A device's icon wherever it shows (./icon.ts): its own, or the default for its likely system
// (`status.likely_os`, #224), or for a device.
import { Icon } from '../icons/Icon'
import { defaultDeviceIcon } from './icon'

export function DeviceIcon({ icon, os, size, x, y, className }: { icon?: string | null; os?: string | null; size?: number | string; x?: number; y?: number; className?: string }) {
  return <Icon name={icon} fallback={defaultDeviceIcon(os)} size={size} x={x} y={y} className={className} />
}
