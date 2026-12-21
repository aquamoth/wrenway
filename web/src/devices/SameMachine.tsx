// Same machine as… (#287), which a device's sheet opens over itself: a sheet listing the other devices,
// those with the same name first (./sameMachine.ts). A tap on one asks in a confirmation dialog, which
// names the other device and says which name and group the machine keeps; Merge dismisses this sheet
// and makes the two one machine once it has slid away. The router keeps the one it knew first, so the
// sheet the owner started from may be the one that goes: `onMerged` hands on the machine's id.
import { useState } from 'react'
import { api, type Device } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { useGroups } from '../groups/live'
import { GroupPill } from '../groups/GroupPill'
import { BottomSheet, dismissThen } from '../ui/BottomSheet'
import { ConfirmDialog } from '../ui/ConfirmDialog'
import type { SheetProps } from '../ui/sheets'
import { DeviceIcon } from './DeviceIcon'
import { useShownDevices } from './shown'
import { candidates, mergeQuestion } from './sameMachine'

export function SameMachineSheet({ id, onMerged, open, onClose }: SheetProps & { id: string; onMerged: (id: string) => void }) {
  const device = useLive('devices')?.find((d) => d.id === id)
  const devices = useShownDevices()
  const groups = useGroups()
  const [picked, setPicked] = useState<Device>()
  const groupName = (id: string) => groups?.find((g) => g.id === id)?.spec.name ?? id
  if (!device) return null
  const others = devices ? candidates(devices, device) : []
  const question = picked && mergeQuestion(device, picked, groupName)
  const merge = async (other: Device) => {
    const { data } = await write(api.POST('/api/v1/devices/{id}/merge', { params: { path: { id } }, body: { with: other.id } }))
    if (data) onMerged(data.id)
  }
  return (
    <BottomSheet open={open} onClose={onClose} label="Same machine as…">
      <h2 className="px-1 text-xl font-semibold">Same machine as…</h2>
      {devices && others.length === 0 && <p className="mt-4 px-1 text-sm text-slate-500">No other devices</p>}
      {others.length > 0 && (
        <div className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
          {others.map((other) => (
            <button key={other.id} type="button" onClick={() => setPicked(other)} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
              <span className="flex w-8 justify-center text-2xl text-slate-600" aria-hidden="true">
                <DeviceIcon icon={other.spec.icon} os={other.status.likely_os} />
              </span>
              <span className="min-w-0 flex-1 truncate font-medium">{other.spec.name}</span>
              <GroupPill id={other.spec.group} />
            </button>
          ))}
        </div>
      )}
      {picked && question && (
        <ConfirmDialog
          open={open}
          title={question.title}
          action="Merge"
          onConfirm={() => dismissThen(onClose, () => merge(picked))}
          onCancel={() => setPicked(undefined)}
        >
          <p>{question.text}</p>
        </ConfirmDialog>
      )}
    </BottomSheet>
  )
}
