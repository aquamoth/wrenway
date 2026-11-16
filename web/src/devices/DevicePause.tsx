// A device's own pause button, wide under the head of its sheet. It shows the device's own
// `spec.paused`, as the appliance has it: its access group's pause is the group's, shown as a dot on
// that group's choice in the same sheet.
import { api, type Device } from '../api/client'
import { PauseButton } from '../ui/PauseButton'

export function DevicePause({ device }: { device: Device }) {
  const setPaused = (paused: boolean) =>
    api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { paused } } })
  return <PauseButton paused={device.spec.paused} name={device.spec.name} setPaused={setPaused} wide />
}
