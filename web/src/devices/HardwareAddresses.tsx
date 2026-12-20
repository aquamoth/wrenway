// A device's hardware addresses, once it has several (#287): the owner said devices are one machine.
// Each but the first, the one the router first knew the device by, has Not this machine, which splits
// it off as a device of its own again (in Untrusted, in Home before Activate); History's Roll back
// undoes it.
import { api, type Device } from '../api/client'
import { write } from '../api/write'
import { Section } from '../ui/Section'

export function HardwareAddresses({ device }: { device: Device }) {
  const addresses = device.status.hardware_addresses
  if (addresses.length < 2) return null
  const split = (hardware_address: string) =>
    write(api.POST('/api/v1/devices/{id}/split', { params: { path: { id: device.id } }, body: { hardware_address } }))
  return (
    <Section title="Hardware addresses">
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {addresses.map((address, n) => (
          <div key={address} className="flex min-h-10 items-center justify-between gap-4 py-2">
            <span className="font-mono font-medium">{address}</span>
            {n > 0 && (
              <button type="button" onClick={() => void split(address)} className="shrink-0 font-medium text-blue-700 active:text-blue-900">
                Not this machine
              </button>
            )}
          </div>
        ))}
      </div>
    </Section>
  )
}
