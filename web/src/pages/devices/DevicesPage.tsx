// The Devices page, grown from variant A of prototype/daily-phone-ui: every device, live, each row
// opening its bottom sheet. Only what this build knows is shown: no speeds, bands or search yet.
import { useCallback, useRef, useState } from 'react'
import { useLive } from '../../api/live'
import type { Device } from '../../api/client'
import { DeviceSheet } from './DeviceSheet'
import { groupName } from './groups'

export function DevicesPage() {
  const devices = useLive('devices')
  const [openId, setOpenId] = useState<string | null>(null)
  // The sheet keeps showing its device while it slides away.
  const shownId = useRef<string | null>(null)
  if (openId) shownId.current = openId
  const shown = devices?.find((d) => d.id === shownId.current)
  const close = useCallback(() => setOpenId(null), [])

  return (
    <div>
      <h1 className="mt-6 mb-3 text-2xl font-bold">Devices</h1>
      {devices?.length === 0 && <p className="text-slate-500">No devices yet.</p>}
      {devices && devices.length > 0 && (
        <div className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
          {devices.map((d) => <DeviceRow key={d.id} device={d} onOpen={() => setOpenId(d.id)} />)}
        </div>
      )}
      {shown && <DeviceSheet device={shown} open={openId !== null} onClose={close} />}
    </div>
  )
}

function DeviceRow({ device, onOpen }: { device: Device; onOpen: () => void }) {
  return (
    <button type="button" onClick={onOpen} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
      <span className="text-2xl" aria-hidden="true">❔</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{device.spec.name}</span>
        <span className="block truncate text-xs text-slate-500">{groupName(device.spec.group)}</span>
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
