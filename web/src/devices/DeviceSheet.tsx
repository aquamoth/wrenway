// One device in a bottom sheet, grown from the device page of prototype/daily-phone-ui (variant A):
// its head (icon, name as an inline field, and the access group it is in, with that group's access as
// a dot), its own pause button, a word on what that group means for it where that matters, and what
// the appliance knows about it. Each part is a component of its own, in the order the sheet shows
// them; a control for the device goes in under the head.
import { api, MAX_NAME, type Device, type Group } from '../api/client'
import { useLive } from '../api/live'
import type { SheetProps } from '../daily/sheets'
import { AccessDot } from '../groups/access'
import { useGroup } from '../groups/live'
import { lookOf } from '../groups/look'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { DevicePause } from './DevicePause'

export function DeviceSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const device = useLive('devices')?.find((d) => d.id === id)
  const group = useGroup(device?.spec.group ?? '')
  if (!device) return null
  // A device in the Black hole reaches nothing, for good: a pause would change nothing, and its
  // group's access would say nothing true, so neither shows.
  const offNetwork = device.spec.group === 'black_hole'
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name}>
      <DeviceHead device={device} group={group} showAccess={!offNetwork} />
      {!offNetwork && (
        <div className="mt-4">
          <DevicePause device={device} />
        </div>
      )}
      <DeviceNotice group={device.spec.group} />
      <DeviceDetails device={device} />
    </BottomSheet>
  )
}

/** The device's icon and name, renamed in place, and under it the access group it is in, with that group's access as a dot. */
function DeviceHead({ device, group, showAccess }: { device: Device; group: Group | undefined; showAccess: boolean }) {
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { name } } })
    return !error
  }
  return (
    <div>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">❔</span>
        <InlineField label="Name" value={device.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
      <p className="mt-2 flex items-center gap-1.5 text-sm text-slate-600">
        <span aria-hidden="true">{lookOf(device.spec.group).icon}</span>
        {group?.spec.name ?? device.spec.group}
        {group && showAccess && <AccessDot group={group} />}
      </p>
    </div>
  )
}

/** What being in its access group means for the device, where the web UI has words for it (Untrusted, the Black hole). */
function DeviceNotice({ group }: { group: string }) {
  const { forDevice } = lookOf(group)
  if (!forDevice) return null
  return <p className={cx('mt-4 rounded-2xl p-4 text-sm', forDevice.note)}>{forDevice.text}</p>
}

/** What the appliance knows about the device. */
function DeviceDetails({ device }: { device: Device }) {
  const rows: [string, string][] = [
    ['Right now', device.status.online ? 'Online' : 'Offline'],
    ['Address', device.status.ip_address ?? '—'],
    ['Hardware address', device.status.hardware_addresses.join(', ')],
  ]
  return (
    <Section title="Details">
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </Section>
  )
}
