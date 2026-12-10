// The access group a device is in, as one choice per group, by the names the appliance has for them:
// the same control on the device's sheet in the wizard's Devices step and in the daily view. Picking
// a group is the decision, and moves the device at once, as every edit in a sheet does; out of
// Untrusted, that is promoting it. The chosen group is the one the appliance has, outlined blue as the
// chosen port is on the WAN sheet (filled blue is only for a primary button). A group the lockout
// rules rule out for the device this page is on (./lockout.ts) is grayed out and does nothing, with
// the reason as its tooltip and accessible description, so it is never offered and then refused. A
// choice the appliance refused all the same is outlined red, and its message shows over the screen;
// a tap on any choice, the chosen one too, clears the red. A group whose access something stops,
// such as a pause, has its access dot after its name, so a device's own pause button, green while
// its group is paused, isn't taken for the whole story. While the page can't reach the router every
// choice is grayed out the same way (ui/send.ts); a tapped choice shows a spinner until the appliance
// has answered.
import { useState } from 'react'
import { api, type Device } from '../api/client'
import { write } from '../api/write'
import { AccessDot } from '../groups/access'
import { useGroups } from '../groups/live'
import { GroupIcon } from '../groups/GroupIcon'
import { cx } from '../ui/cx'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { moveRuledOut } from './lockout'

export function GroupChooser({ device }: { device: Device }) {
  const groups = useGroups()
  const { hint, pending, send } = useSend()
  const [refused, setRefused] = useState<string | null>(null)
  const moveTo = async (group: string) => {
    const { refusal } = await write(api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { group } } }))
    if (refusal) setRefused(group)
  }
  return (
    <div role="radiogroup" aria-label="Access group" className="mt-4 grid grid-cols-2 gap-2">
      {groups?.map((g) => {
        const chosen = g.id === device.spec.group
        const ruledOut = moveRuledOut(device, g)
        const why = ruledOut ?? hint
        return (
          <button
            key={g.id}
            type="button"
            role="radio"
            aria-checked={chosen}
            {...blocked(why)}
            aria-busy={pending === g.id || undefined}
            onClick={(e) => {
              e.currentTarget.blur()
              if (why) return
              setRefused(null)
              if (!chosen) send(g.id, () => moveTo(g.id))
            }}
            className={cx(
              'flex min-h-14 items-center gap-2 rounded-xl px-3 text-left font-semibold ring-2',
              why ? 'cursor-not-allowed bg-slate-100 text-slate-400' : 'bg-white shadow-sm',
              chosen ? 'text-blue-700 ring-blue-600' : g.id === refused ? 'ring-red-500' : 'ring-transparent',
            )}
          >
            <span className={cx('text-xl', why && 'opacity-40')} aria-hidden="true">
              <GroupIcon id={g.id} />
            </span>
            {g.spec.name}
            {g.status.access !== 'free' && <AccessDot group={g} />}
            {pending === g.id && <Spinner className="ml-auto text-blue-600" />}
          </button>
        )
      })}
    </div>
  )
}
