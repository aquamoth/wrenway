// One device in a bottom sheet, on the Devices step, grown from the device sheet on
// prototype/first-boot-journey: its name as an inline field in the head, and the access group it
// belongs in, as four choices. Picking a group is the decision, and applies at once, as every edit
// in a sheet does. The chosen group is the one the appliance has, drawn in blue, and a choice the
// appliance refused is outlined red. Done dismisses the sheet.
import { useState } from 'react'
import { api, type Device } from '../../api/client'
import { GROUPS } from '../../pages/devices/groups'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { InlineField } from '../../ui/InlineField'

export function DeviceSheet({ device, open, onClose }: { device: Device; open: boolean; onClose: () => void }) {
  const [refused, setRefused] = useState<string | null>(null)
  const path = { id: device.id }
  const rename = async (name: string) => {
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path }, body: { spec: { name } } })
    return !error
  }
  const place = async (group: string) => {
    setRefused(null)
    const { error } = await api.PATCH('/api/v1/devices/{id}', { params: { path }, body: { spec: { group } } }).catch(() => ({ error: true }))
    if (error) setRefused(group)
  }
  return (
    <BottomSheet open={open} onClose={onClose} label={device.spec.name} actions={[{ label: 'Done', primary: true, leaves: true }]}>
      <div className="flex items-center gap-3">
        <span className="text-4xl" aria-hidden="true">❔</span>
        <InlineField label="Name" value={device.spec.name} save={rename} maxLength={64} className="min-w-0 flex-1" />
      </div>
      <div role="radiogroup" aria-label="Access group" className="mt-4 grid grid-cols-2 gap-2">
        {GROUPS.map((g) => {
          const chosen = g.id === device.spec.group
          return (
            <button
              key={g.id}
              type="button"
              role="radio"
              aria-checked={chosen}
              onClick={(e) => {
                e.currentTarget.blur()
                if (!chosen) void place(g.id)
              }}
              className={cx(
                'flex min-h-14 items-center gap-2 rounded-xl px-3 text-left font-semibold',
                chosen ? 'bg-blue-600 text-white ring-1 ring-blue-600' : 'bg-white',
                !chosen && (g.id === refused ? 'ring-2 ring-red-500' : 'ring-1 ring-slate-200'),
              )}
            >
              <span className="text-xl" aria-hidden="true">{g.icon}</span>
              {g.name}
            </button>
          )
        })}
      </div>
    </BottomSheet>
  )
}
