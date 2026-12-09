// The Devices step, grown from the known-devices step on prototype/first-boot-journey: every
// device the appliance knows that the web UI shows (devices/shown.ts: not one in Untrusted while it is
// offline), live, so one that asks for an address meanwhile appears by itself.
// That is every device the router heard, whether it asked for an address or has a fixed one. Each
// row tags the device this page is on, shows the device's access group in a pill, and opens the
// device's bottom sheet, where it is renamed in place and placed in Home, Visitors, Untrusted or the
// Black hole: the daily view's list and sheet, as first boot has them (devices/DeviceList.tsx,
// `firstBoot`).
//
// Every device found during setup starts in Home, served from Home's subnet, and stays there through
// Activate unless the owner places it elsewhere (docs/adr/0004). Each choice is saved at once, so it
// survives a restart and a return to the step. Nothing is routed until Activate, so the choices take
// effect then.
import { DeviceList } from '../../devices/DeviceList'
import { useShownDevices } from '../../devices/shown'
import { StepActions, type StepProps } from '../step'

export function DevicesStep({ next }: StepProps) {
  const devices = useShownDevices()
  return (
    <div>
      <DeviceList devices={devices} empty="No devices yet." showGroup firstBoot />
      <StepActions
        actions={[{ label: 'Next', primary: true, leaves: true, onClick: next }]}
      />
    </div>
  )
}
