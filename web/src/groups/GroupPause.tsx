// An access group's pause button: on its card on the Family tab, and wide under the head of its
// sheet. It shows `spec.paused` as the appliance has it, and a tap sets the other.
import { api, type Group } from '../api/client'
import { PauseButton } from '../ui/PauseButton'

export function GroupPause({ group, wide }: { group: Group; wide?: boolean }) {
  const setPaused = (paused: boolean) =>
    api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec: { paused } } })
  return <PauseButton paused={group.spec.paused} name={group.spec.name} setPaused={setPaused} wide={wide} />
}
