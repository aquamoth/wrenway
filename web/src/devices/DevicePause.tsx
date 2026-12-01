// A device's own pause button, wide under the head of its sheet. It shows the device's own
// `spec.paused`, as the appliance has it: its access group's pause is the group's, shown as a dot on
// that group's choice in the same sheet. On the device this page is on, the lockout rules rule a
// pause out (./lockout.ts): the button is grayed out and does nothing, with the reason as its
// tooltip. A pause the appliance refuses all the same shows the refusal's message over the screen,
// and the button stays as it was.
import { api, type Device } from '../api/client'
import { PauseButton } from '../ui/PauseButton'
import { refuse } from '../ui/Refusal'
import { pauseRuledOut } from './lockout'

export function DevicePause({ device }: { device: Device }) {
  const setPaused = async (paused: boolean) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { paused } } })
    if (error) refuse(error.message)
  }
  return <PauseButton paused={device.spec.paused} name={device.spec.name} setPaused={setPaused} ruledOut={pauseRuledOut(device)} wide />
}
