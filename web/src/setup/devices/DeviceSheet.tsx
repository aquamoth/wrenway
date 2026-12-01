// One device in a bottom sheet, on the Devices step, grown from the device sheet on
// prototype/first-boot-journey: its name as an inline field in the head, and the access group it
// belongs in, as one choice per group (`GroupChooser`, the same control as on the daily view's device
// sheet). Done dismisses the sheet.
import { api, MAX_NAME, type Device } from '../../api/client'
import { GroupChooser } from '../../devices/GroupChooser'
import { BottomSheet } from '../../ui/BottomSheet'
import { InlineField } from '../../ui/InlineField'
import { refuseUnreachable } from '../../ui/Refusal'

export function DeviceSheet({ device, open, onClose }: { device: Device; open: boolean; onClose: () => void }) {
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { name } } })
    refuseUnreachable(error)
    return !error
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name} actions={[{ label: 'Done', primary: true, leaves: true }]}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">❔</span>
        <InlineField label="Name" value={device.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
      <GroupChooser device={device} />
    </BottomSheet>
  )
}
