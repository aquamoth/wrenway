// A list of devices in a white card, each row opening the device's sheet; a short line instead while
// there are none, and nothing until the appliance has said.
import type { Device } from '../api/client'
import { DeviceRow } from './DeviceRow'

export function DeviceList({ devices, empty, showGroup = false }: { devices: Device[] | undefined; empty: string; showGroup?: boolean }) {
  if (!devices) return null
  if (devices.length === 0) return <p className="px-1 text-sm text-slate-500">{empty}</p>
  return (
    <div className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
      {devices.map((d) => <DeviceRow key={d.id} device={d} showGroup={showGroup} />)}
    </div>
  )
}
