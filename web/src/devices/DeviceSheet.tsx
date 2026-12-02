// One device in a bottom sheet, grown from the device page of prototype/daily-phone-ui (variant A):
// its head (icon, and name as an inline field), its own pause button, the access group it is in, as
// one choice per group, which moves it at once (promoting it, out of Untrusted), a word on what that
// group means for it where that matters, and what the appliance knows about it. Each part is a
// component of its own, in the order the sheet shows them; a control for the device goes in under
// the head.
//
// On first boot's Devices step (`firstBoot`, grown from the device sheet on
// prototype/first-boot-journey) nothing is routed until Activate, so the sheet only renames the device
// and places it in a group, with Done to dismiss it.
import { api, MAX_NAME, type Device } from '../api/client'
import { useLive } from '../api/live'
import { IN_PLACE, write } from '../api/write'
import type { SheetProps } from '../ui/sheets'
import { lookOf } from '../groups/look'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { DevicePause } from './DevicePause'
import { GroupChooser } from './GroupChooser'

export function DeviceSheet({ id, firstBoot = false, open, onClose }: SheetProps & { id: string; firstBoot?: boolean }) {
  const device = useLive('devices')?.find((d) => d.id === id)
  if (!device) return null
  if (firstBoot) {
    return (
      <BottomSheet open={open} onClose={onClose} label={device.spec.name} actions={[{ label: 'Done', primary: true, leaves: true }]}>
        <DeviceHead device={device} />
        <GroupChooser device={device} />
      </BottomSheet>
    )
  }
  // A device in the Black hole reaches nothing, for good: a pause would change nothing, so it shows
  // no pause button.
  const offNetwork = device.spec.group === 'black_hole'
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name}>
      <DeviceHead device={device} />
      {!offNetwork && (
        <div className="mt-4">
          <DevicePause device={device} />
        </div>
      )}
      <GroupChooser device={device} />
      <DeviceNotice group={device.spec.group} />
      <DeviceDetails device={device} />
    </BottomSheet>
  )
}

/** The device's icon and name, renamed in place. */
function DeviceHead({ device }: { device: Device }) {
  const rename = async (name: string) => !(await write(api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { name } } }), IN_PLACE)).refusal
  return (
    <div className="flex items-center gap-3">
      <span className="text-4xl" aria-hidden="true">❔</span>
      <InlineField label="Name" value={device.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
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
