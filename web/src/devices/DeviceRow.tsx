// One device in a list (docs/design/interaction.md): its icon, its name (tagged "this device" when the
// appliance says this page is on it), a status line with whether it is on the network now, the pill of
// its access group where the list mixes groups, and a chevron. A tap opens its bottom sheet.
import type { Device } from '../api/client'
import { useOpenSheet } from '../daily/sheets'
import { GroupPill } from '../groups/GroupPill'
import { cx } from '../ui/cx'
import { DeviceSheet } from './DeviceSheet'

export function DeviceRow({ device, showGroup = false }: { device: Device; showGroup?: boolean }) {
  const openSheet = useOpenSheet()
  const { online } = device.status
  return (
    <button
      type="button"
      onClick={() => openSheet((sheet) => <DeviceSheet id={device.id} {...sheet} />)}
      className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50"
    >
      <span className="w-8 text-center text-2xl" aria-hidden="true">❔</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">
          {device.spec.name}{' '}
          {device.status.this_device && <span className="ml-1 rounded bg-blue-100 px-1.5 text-[11px] font-semibold text-blue-700">this device</span>}
        </span>
        <span className={cx('block truncate text-xs', online ? 'text-emerald-700' : 'text-slate-500')}>{online ? 'Online' : 'Offline'}</span>
      </span>
      {showGroup && <GroupPill id={device.spec.group} />}
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
