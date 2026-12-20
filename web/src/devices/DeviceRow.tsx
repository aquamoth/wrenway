// One device in a list (docs/design/interaction.md): its icon, its name (tagged "this device" when the
// appliance says this page is on it), a status line with whether it is on the network now (or, while it
// moves to its group's subnet, that it does and by when, #197, ./moving.ts), the pill of
// its access group where the list mixes groups, and a chevron. A tap opens its bottom sheet. On first
// boot's Devices step (`firstBoot`) nothing is routed yet, so it has no status line, and its sheet
// only names it and places it in a group (./DeviceSheet.tsx). A device still on the old network
// (#321, ./oldNetwork.ts) says so in its status line instead, orange, on first boot too.
import type { Device } from '../api/client'
import { GroupPill } from '../groups/GroupPill'
import { useGroup } from '../groups/live'
import { cx } from '../ui/cx'
import { useOpenSheet } from '../ui/sheets'
import { DeviceSheet } from './DeviceSheet'
import { DeviceIcon } from './DeviceIcon'
import { movingLine } from './moving'
import { OLD_NETWORK } from './oldNetwork'
import { ThisDeviceTag } from './ThisDeviceTag'

export function DeviceRow({ device, showGroup = false, firstBoot = false }: { device: Device; showGroup?: boolean; firstBoot?: boolean }) {
  const openSheet = useOpenSheet()
  const { online, moving, old_network: old } = device.status
  const group = useGroup(device.spec.group)?.spec.name ?? device.spec.group
  const line = old ? OLD_NETWORK : moving ? movingLine(moving, group) : online ? 'Online' : 'Offline'
  const colour = old || moving?.overdue ? 'text-orange-700' : moving ? 'text-amber-700' : online ? 'text-emerald-700' : 'text-slate-500'
  return (
    <button
      type="button"
      onClick={() => openSheet((sheet) => <DeviceSheet id={device.id} firstBoot={firstBoot} {...sheet} />)}
      className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50"
    >
      <span className="flex w-8 justify-center text-2xl text-slate-600" aria-hidden="true">
        <DeviceIcon icon={device.spec.icon} os={device.status.likely_os} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">
          {device.spec.name}{' '}
          <ThisDeviceTag device={device} />
        </span>
        {(!firstBoot || old) && <span className={cx('block text-xs', old ? 'whitespace-normal' : 'truncate', colour)}>{line}</span>}
      </span>
      {showGroup && <GroupPill id={device.spec.group} />}
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
