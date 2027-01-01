// The Devices tab, grown from variant A of prototype/daily-phone-ui: the router, the switches and the access
// points (InfrastructureSection.tsx), and every device the web UI shows
// (devices/shown.ts: not one in Untrusted while it is offline), live, in the order the appliance
// first saw them, each row with its access group's pill and opening the device's sheet. Right of the
// title, Reserved addresses opens every address reserved for a device (#496), also for those not listed
// here. Only what this build knows is shown: no speeds, bands, search or sorting yet.
import type { TabProps } from '../../daily/tab'
import { DeviceList } from '../../devices/DeviceList'
import { ReservedAddressesSheet } from '../../devices/ReservedAddressesSheet'
import { useShownDevices } from '../../devices/shown'
import { useOpenSheet } from '../../ui/sheets'
import { InfrastructureSection } from './InfrastructureSection'

export function DevicesTab({ go }: TabProps) {
  const openSheet = useOpenSheet()
  return (
    <div>
      <InfrastructureSection go={go} />
      <div className="mt-6 mb-3 flex items-baseline justify-between gap-3">
        <h1 className="text-2xl font-bold">Devices</h1>
        <button type="button" onClick={() => openSheet((sheet) => <ReservedAddressesSheet {...sheet} />)} className="text-sm font-semibold text-blue-600">
          Reserved addresses
        </button>
      </div>
      <DeviceList devices={useShownDevices()} empty="No devices yet." showGroup />
    </div>
  )
}
