// A device's own pause button, wide under the head of its sheet. It shows the device's own
// `spec.paused`, as the appliance has it: its access group's pause is the group's, shown as a dot on
// that group's choice in the same sheet. A pause the appliance refuses, such as of the device this
// page is on, shows the refusal's message over the screen, and the button stays as it was.
import { api, type Device } from '../api/client'
import { PauseButton } from '../ui/PauseButton'
import { useRefusal } from '../ui/Refusal'

export function DevicePause({ device }: { device: Device }) {
  const { note, refuse } = useRefusal()
  const setPaused = async (paused: boolean) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { paused } } })
    if (error) refuse(error.message)
  }
  return (
    <>
      <PauseButton paused={device.spec.paused} name={device.spec.name} setPaused={setPaused} wide />
      {note}
    </>
  )
}
