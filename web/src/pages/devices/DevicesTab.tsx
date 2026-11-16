// The Devices tab, grown from variant A of prototype/daily-phone-ui: every device, live, in the order
// the appliance first saw them, each row with its access group's pill and opening the device's sheet.
// Only what this build knows is shown: no speeds, bands, search or sorting yet.
import { useLive } from '../../api/live'
import { DeviceRow } from '../../devices/DeviceRow'

export function DevicesTab() {
  const devices = useLive('devices')
  return (
    <div>
      <h1 className="mt-6 mb-3 text-2xl font-bold">Devices</h1>
      {devices?.length === 0 && <p className="text-slate-500">No devices yet.</p>}
      {devices && devices.length > 0 && (
        <div className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
          {devices.map((d) => <DeviceRow key={d.id} device={d} showGroup />)}
        </div>
      )}
    </div>
  )
}
