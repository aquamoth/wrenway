// The Devices step, grown from the known-devices step on prototype/first-boot-journey: every
// device the appliance knows, live, so one that asks for an address meanwhile appears by itself.
// That is every device that asked for an address, and every device with a fixed address a scan
// found; Scan again (or Scan the network, before any scan) looks again from here. Each row tags the device this page is on, and shows the device's access group in a pill and opens the device's bottom
// sheet, where it is renamed in place and placed in Home, Visitors, Untrusted or the Black hole.
//
// Every device starts in Untrusted, but the one driving setup (the one the admin password was saved
// from), which the core placed in Home. Each choice is saved at once, so it survives a restart and a
// return to the step. Nothing is routed until Activate, so the choices take effect then.
import { useCallback, useRef, useState } from 'react'
import type { Device } from '../../api/client'
import { useLive } from '../../api/live'
import { ThisDeviceTag } from '../../devices/ThisDeviceTag'
import { GroupPill } from '../../groups/GroupPill'
import { scanAction, useScan } from '../../infrastructure/scan'
import { StepActions, type StepProps } from '../step'
import { DeviceSheet } from './DeviceSheet'

export function DevicesStep({ next }: StepProps) {
  const devices = useLive('devices')
  const scan = useScan()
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
      <StepActions
        actions={[
          { label: 'Next', primary: true, leaves: true, onClick: () => void next() },
          scanAction(scan, scan.latest ? 'Scan again' : 'Scan the network'),
        ]}
      />
    </div>
  )
}

function DeviceRow({ device, onOpen }: { device: Device; onOpen: () => void }) {
  return (
    <button type="button" onClick={onOpen} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
      <span className="w-8 text-center text-2xl" aria-hidden="true">❔</span>
      <span className="min-w-0 flex-1 truncate font-medium">
        {device.spec.name} <ThisDeviceTag device={device} />
      </span>
      <GroupPill id={device.spec.group} />
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
