// A device's own pause button, wide under the head of its sheet. It shows the device's own
// `spec.paused`, as the appliance has it: its access group's pause is the group's, shown as a dot on
// that group's choice in the same sheet. On the device this page is on, the lockout rules rule a
// pause out: the button is grayed out and does nothing, with the reason as its
// tooltip. A pause the appliance refuses all the same shows the refusal's message over the screen,
// and the button stays as it was.
import { api, type Device } from '../api/client'
import { write } from '../api/write'
import { PauseButton } from '../ui/PauseButton'

export function DevicePause({ device }: { device: Device }) {
  const setPaused = (paused: boolean) => write(api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { paused } } }))
  return <PauseButton paused={device.spec.paused} name={device.spec.name} setPaused={setPaused} ruledOut={device.status.lockout?.pause ?? undefined} wide />
}
