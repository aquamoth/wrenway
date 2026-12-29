// The Devices tab, grown from variant A of prototype/daily-phone-ui: every device the web UI shows
// (devices/shown.ts: not one in Untrusted while it is offline), live, in the order the appliance
// first saw them, each row with its access group's pill and opening the device's sheet. Right of the
// title, Reserved addresses opens every address reserved for a device (#496), also for those not listed
// here. Only what this build knows is shown: no speeds, bands, search or sorting yet.
import { DeviceList } from '../../devices/DeviceList'
import { ReservedAddressesSheet } from '../../devices/ReservedAddressesSheet'
import { useShownDevices } from '../../devices/shown'
import { useOpenSheet } from '../../ui/sheets'

export function DevicesTab() {
  const openSheet = useOpenSheet()
  return (
    <div>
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
