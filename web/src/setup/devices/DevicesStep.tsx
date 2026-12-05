// The Devices step, grown from the known-devices step on prototype/first-boot-journey: every
// device the appliance knows that the web UI shows (devices/shown.ts: not one in Untrusted while it is
// offline), live, so one that asks for an address meanwhile appears by itself.
// That is every device that asked for an address, and every device with a fixed address a scan
// found; Scan again (or Scan the network, before any scan) looks again from here. Each row tags the
// device this page is on, shows the device's access group in a pill, and opens the device's bottom
// sheet, where it is renamed in place and placed in Home, Visitors, Untrusted or the Black hole: the
// daily view's list and sheet, as first boot has them (devices/DeviceList.tsx, `firstBoot`).
//
// Every device starts in Untrusted, but the one driving setup (the one the admin password was saved
// from), which the core placed in Home. Each choice is saved at once, so it survives a restart and a
// return to the step. Nothing is routed until Activate, so the choices take effect then.
import { DeviceList } from '../../devices/DeviceList'
import { useShownDevices } from '../../devices/shown'
import { scanAction, useScan } from '../../infrastructure/scan'
import { StepActions, type StepProps } from '../step'

export function DevicesStep({ next }: StepProps) {
  const devices = useShownDevices()
  const scan = useScan()
  return (
    <div>
      <DeviceList devices={devices} empty="No devices yet." showGroup firstBoot />
      <StepActions
        actions={[
          { label: 'Next', primary: true, leaves: true, onClick: next },
          scanAction(scan, scan.latest ? 'Scan again' : 'Scan the network'),
        ]}
      />
    </div>
  )
}
