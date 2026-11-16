// One device in a bottom sheet, grown from the device page of prototype/daily-phone-ui (variant A):
// its head (icon, name as an inline field, and the access group it is in), a word on what that group
// means for it where that matters, and what the appliance knows about it. Each part is a component
// of its own, in the order the sheet shows them; a control for the device goes in under the head.
import { api, type Device, type Group } from '../api/client'
import { useLive } from '../api/live'
import type { SheetProps } from '../daily/sheets'
import { useGroup } from '../groups/live'
import { lookOf } from '../groups/look'
import { BottomSheet } from '../ui/BottomSheet'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'

export function DeviceSheet({ id, open, onClose }: SheetProps & { id: string }) {
  const device = useLive('devices')?.find((d) => d.id === id)
  const group = useGroup(device?.spec.group ?? '')
  if (!device) return null
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name}>
      <DeviceHead device={device} group={group} />
      {group && <DeviceNotice group={group} />}
      <DeviceDetails device={device} />
    </BottomSheet>
  )
}

/** The device's icon and name, renamed in place, and under it the access group it is in. */
function DeviceHead({ device, group }: { device: Device; group: Group | undefined }) {
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { name } } })
    return !error
  }
  return (
    <div>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">❔</span>
        <InlineField label="Name" value={device.spec.name} save={rename} maxLength={64} className="min-w-0 flex-1" />
      </div>
      <p className="mt-2 flex items-center gap-1.5 text-sm text-slate-600">
        <span aria-hidden="true">{lookOf(device.spec.group).icon}</span>
        {group?.spec.name ?? device.spec.group}
      </p>
    </div>
  )
}

/** What being in Untrusted or the Black hole means for the device; nothing for any other group. */
function DeviceNotice({ group }: { group: Group }) {
  if (group.id === 'untrusted')
    return <p className="mt-4 rounded-2xl border border-amber-200 bg-amber-50 p-4 text-sm">The appliance doesn't recognise this device. It can't reach anything at home while you decide.</p>
  if (group.id === 'black_hole')
    return <p className="mt-4 rounded-2xl bg-slate-900 p-4 text-sm text-white">Looks online to itself. Every packet is logged and dropped.</p>
  return null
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
