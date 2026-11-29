// An access group's pause button: on its card on the Family tab, and wide under the head of its
// sheet. It shows `spec.paused` as the appliance has it, and a tap sets the other. A pause the
// appliance refuses, such as of the group the device this page is on is in, shows the refusal's
// message over the screen, and the button stays as it was.
import { api, type Group } from '../api/client'
import { PauseButton } from '../ui/PauseButton'
import { useRefusal } from '../ui/Refusal'

export function GroupPause({ group, wide }: { group: Group; wide?: boolean }) {
  const { note, refuse } = useRefusal()
  const setPaused = async (paused: boolean) => {
    const { error } = await api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec: { paused } } })
    if (error) refuse(error.message)
  }
  return (
    <>
      <PauseButton paused={group.spec.paused} name={group.spec.name} setPaused={setPaused} wide={wide} />
      {note}
    </>
  )
}
