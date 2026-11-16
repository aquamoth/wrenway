// The Devices step, grown from the known-devices step on prototype/first-boot-journey: every
// device the appliance knows, live, so one that asks for an address meanwhile appears by itself.
// So far that is every device that asked for an address; the scan, a later slice, adds the ones
// it finds. Each row shows the device's access group in a pill and opens the device's bottom
// sheet, where it is renamed in place and placed in Home, Visitors, Untrusted or the Black hole.
//
// Every device starts in Untrusted. Each choice is saved at once, so it survives a restart and a
// return to the step. Nothing is routed until Activate, so the choices take effect then.
import { useCallback, useRef, useState } from 'react'
import type { Device } from '../../api/client'
import { useLive } from '../../api/live'
import { GROUPS } from '../../pages/devices/groups'
import { cx } from '../../ui/cx'
import { StepActions, type StepProps } from '../step'
import { DeviceSheet } from './DeviceSheet'

/** Each built-in group's pill, in the prototype's colours. */
const PILL: Record<string, string> = {
  home: 'bg-emerald-100 text-emerald-800',
  visitors: 'bg-blue-100 text-blue-800',
  untrusted: 'bg-amber-100 text-amber-900',
  black_hole: 'bg-slate-800 text-white',
}

export function DevicesStep({ next }: StepProps) {
  const devices = useLive('devices')
  const [openId, setOpenId] = useState<string | null>(null)
  // The sheet keeps showing its device while it slides away.
  const shownId = useRef<string | null>(null)
  if (openId) shownId.current = openId
  const shown = devices?.find((d) => d.id === shownId.current)
  const close = useCallback(() => setOpenId(null), [])

  return (
    <div>
      {devices?.length === 0 && <p className="text-center text-slate-500">No devices yet.</p>}
      {devices && devices.length > 0 && (
        <div className="divide-y divide-slate-200">
          {devices.map((d) => <DeviceRow key={d.id} device={d} onOpen={() => setOpenId(d.id)} />)}
        </div>
      )}
      {shown && <DeviceSheet key={shown.id} device={shown} open={openId !== null} onClose={close} />}
      <StepActions actions={[{ label: 'Next', primary: true, leaves: true, onClick: () => void next() }]} />
    </div>
  )
}

function DeviceRow({ device, onOpen }: { device: Device; onOpen: () => void }) {
  const group = GROUPS.find((g) => g.id === device.spec.group)
  return (
    <button type="button" onClick={onOpen} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
      <span className="w-8 text-center text-2xl" aria-hidden="true">❔</span>
      <span className="min-w-0 flex-1 truncate font-medium">{device.spec.name}</span>
      <span className={cx('shrink-0 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap', PILL[device.spec.group] ?? 'bg-slate-100 text-slate-600')}>
        {group && <span aria-hidden="true">{group.icon} </span>}
        {group?.name ?? device.spec.group}
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
