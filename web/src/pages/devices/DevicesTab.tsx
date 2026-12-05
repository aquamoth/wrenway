// The Devices tab, grown from variant A of prototype/daily-phone-ui: every device the web UI shows
// (devices/shown.ts: not one in Untrusted while it is offline), live, in the order the appliance
// first saw them, each row with its access group's pill and opening the device's sheet. Only what
// this build knows is shown: no speeds, bands, search or sorting yet.
import { DeviceList } from '../../devices/DeviceList'
import { useShownDevices } from '../../devices/shown'

export function DevicesTab() {
  return (
    <div>
      <h1 className="mt-6 mb-3 text-2xl font-bold">Devices</h1>
      <DeviceList devices={useShownDevices()} empty="No devices yet." showGroup />
    </div>
  )
}
