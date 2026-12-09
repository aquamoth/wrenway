// A list of devices, each row opening the device's sheet; a short line instead while there are none,
// and nothing until the appliance has said. In the daily view it is a white card; on first boot's
// Devices step (`firstBoot`), a plain list on the page, as the wizard's lists are.
import type { Device } from '../api/client'
import { cx } from '../ui/cx'
import { DeviceRow } from './DeviceRow'

export function DeviceList({ devices, empty, showGroup = false, firstBoot = false }: {
  devices: Device[] | undefined
  empty: string
  showGroup?: boolean
  /** On first boot's Devices step (./DeviceRow.tsx, ./DeviceSheet.tsx). */
  firstBoot?: boolean
}) {
  if (!devices) return null
  if (devices.length === 0) return <p className={firstBoot ? 'text-center text-slate-500' : 'px-1 text-sm text-slate-500'}>{empty}</p>
  return (
    <div className={cx('divide-y', firstBoot ? 'divide-slate-200' : 'divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm')}>
      {devices.map((d) => <DeviceRow key={d.id} device={d} showGroup={showGroup} firstBoot={firstBoot} />)}
    </div>
  )
}
