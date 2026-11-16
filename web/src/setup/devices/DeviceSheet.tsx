// One device in a bottom sheet, on the Devices step, grown from the device sheet on
// prototype/first-boot-journey: its name as an inline field in the head, and the access group it
// belongs in, as four choices, by the names the appliance has for them. Picking a group is the
// decision, and applies at once, as every edit in a sheet does. The chosen group is the one the
// appliance has, outlined blue as the chosen port is on the WAN sheet (filled blue is only for the
// primary button, here Done), and a choice the appliance refused is outlined red. Done dismisses the
// sheet.
import { useState } from 'react'
import { api, MAX_NAME, type Device } from '../../api/client'
import { useGroups } from '../../groups/live'
import { lookOf } from '../../groups/look'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { InlineField } from '../../ui/InlineField'

export function DeviceSheet({ device, open, onClose }: { device: Device; open: boolean; onClose: () => void }) {
  const groups = useGroups()
  const [refused, setRefused] = useState<string | null>(null)
  const path = { id: device.id }
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path }, body: { spec: { name } } })
    return !error
  }
  const moveTo = async (group: string) => {
    setRefused(null)
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path }, body: { spec: { group } } }).catch(() => ({ error: true }))
    if (error) setRefused(group)
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name} actions={[{ label: 'Done', primary: true, leaves: true }]}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">❔</span>
        <InlineField label="Name" value={device.spec.name} save={rename} maxLength={MAX_NAME} className="min-w-0 flex-1" />
      </div>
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
            </button>
          )
        })}
      </div>
    </BottomSheet>
  )
}
