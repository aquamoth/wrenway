// An access group's pause button: on its card on the Family tab, and wide under the head of its
// sheet. It shows `spec.paused` as the appliance has it, and a tap sets the other. For the group the
// device this page is on is in, the lockout rules rule a pause out (devices/lockout.ts): the button
// is grayed out and does nothing, with the reason as its tooltip. A pause the appliance refuses all
// the same shows the refusal's message over the screen, and the button stays as it was.
import { api, type Group } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { groupPauseRuledOut } from '../devices/lockout'
import { PauseButton } from '../ui/PauseButton'

export function GroupPause({ group, wide }: { group: Group; wide?: boolean }) {
  const devices = useLive('devices')
  const setPaused = (paused: boolean) => write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec: { paused } } }))
  return <PauseButton paused={group.spec.paused} name={group.spec.name} setPaused={setPaused} ruledOut={groupPauseRuledOut(group, devices)} wide={wide} />
}
