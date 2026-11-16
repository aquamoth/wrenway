// One device in a bottom sheet: its name as an inline field in the head, its access group under
// it, and what the appliance knows about it.
import { api, type Device } from '../../api/client'
import { BottomSheet } from '../../ui/BottomSheet'
import { InlineField } from '../../ui/InlineField'
import { groupName } from './groups'

export function DeviceSheet({ device, open, onClose }: { device: Device; open: boolean; onClose: () => void }) {
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { name } } })
    return !error
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">❔</span>
        <InlineField label="Name" value={device.spec.name} save={rename} maxLength={64} className="min-w-0 flex-1" />
      </div>
      <p className="mt-2 text-sm text-slate-600">{groupName(device.spec.group)}</p>
      <h2 className="mt-6 mb-2 px-1 text-xs font-bold tracking-wide text-slate-500 uppercase">Details</h2>
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {[
          ['Address', device.status.ip_address ?? '—'],
          ['Hardware address', device.status.hardware_addresses.join(', ')],
        ].map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 py-2">
            <span className="text-slate-500">{k}</span>
            <span className="truncate font-medium">{v}</span>
          </div>
        ))}
      </div>
    </BottomSheet>
  )
}
