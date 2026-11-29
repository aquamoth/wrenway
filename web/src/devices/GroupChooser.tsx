// The access group a device is in, as one choice per group, by the names the appliance has for them:
// the same control on the device's sheet in the wizard's Devices step and in the daily view. Picking
// a group is the decision, and moves the device at once, as every edit in a sheet does; out of
// Untrusted, that is promoting it. The chosen group is the one the appliance has, outlined blue as the
// chosen port is on the WAN sheet (filled blue is only for a primary button), and a choice the
// appliance refused is outlined red: the state is in the control, and the refusal's message, such as
// why the device this page is on can't be moved, shows over the screen. A group whose access something
// stops, such as a pause, has its access dot after its name, so a device's own pause button, green
// while its group is paused, isn't taken for the whole story.
import { useState } from 'react'
import { api, type Device } from '../api/client'
import { AccessDot } from '../groups/access'
import { useGroups } from '../groups/live'
import { lookOf } from '../groups/look'
import { cx } from '../ui/cx'
import { useRefusal } from '../ui/Refusal'

export function GroupChooser({ device }: { device: Device }) {
  const groups = useGroups()
  const [refused, setRefused] = useState<string | null>(null)
  const { note, refuse } = useRefusal()
  const moveTo = async (group: string) => {
    setRefused(null)
    try {
      const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path: { id: device.id } }, body: { spec: { group } } })
      if (!error) return
      setRefused(group)
      refuse(error.message)
    } catch {
      // The appliance didn't answer, so it gave no words: the red outline says it all.
      setRefused(group)
    }
  }
  return (
    <>
      <div role="radiogroup" aria-label="Access group" className="mt-4 grid grid-cols-2 gap-2">
        {groups?.map((g) => {
          const chosen = g.id === device.spec.group
          return (
            <button
              key={g.id}
              type="button"
              role="radio"
              aria-checked={chosen}
              onClick={(e) => {
                e.currentTarget.blur()
                if (!chosen) void moveTo(g.id)
              }}
              className={cx(
                'flex min-h-14 items-center gap-2 rounded-xl bg-white px-3 text-left font-semibold shadow-sm ring-2',
                chosen ? 'text-blue-700 ring-blue-600' : g.id === refused ? 'ring-red-500' : 'ring-transparent',
              )}
            >
              <span className="text-xl" aria-hidden="true">{lookOf(g.id).icon}</span>
              {g.spec.name}
              {g.status.access !== 'free' && <AccessDot group={g} />}
            </button>
          )
        })}
      </div>
      {note}
    </>
  )
}
