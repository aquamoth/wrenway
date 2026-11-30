// The tag after a device's name when it is the device this page is on, as the appliance tells by the
// address the page's requests come from (`status.this_device`). Every list of devices shows it, the
// wizard's Devices step and the daily view alike.
import type { Device } from '../api/client'

export function ThisDeviceTag({ device }: { device: Device }) {
  if (!device.status.this_device) return null
  return <span className="ml-1 rounded bg-blue-100 px-1.5 text-[11px] font-semibold text-blue-700">this device</span>
}
