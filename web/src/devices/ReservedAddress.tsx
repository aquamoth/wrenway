// The address reserved for a device (#496), on its sheet: an inline field, empty while there is none, one
// for each of its hardware addresses when it has several. Emptied, the address is no longer reserved. While
// there is none, "Keep 192.168.42.17" beside the title reserves the one the device has now, once that is
// one of its group's. One in another group's subnet than the device is in says which group it waits for.
import { api, type Device, type ReservedAddress } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { useGroup } from '../groups/live'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { inSubnet } from './reserved'

/** Reserves `ip_address` for `id`, a hardware address; true once the appliance took it. */
export const reserve = async (id: string, ip_address: string) => !(await write(api.PUT('/api/v1/reserved-addresses/{id}', { params: { path: { id } }, body: { spec: { ip_address } } }))).refusal

/** Reserves none for it any longer. */
export const release = async (id: string) => !(await write(api.DELETE('/api/v1/reserved-addresses/{id}', { params: { path: { id } } }))).refusal

export function DeviceReservedAddress({ device }: { device: Device }) {
  const all = useLive('reserved_addresses')
  const subnet = useGroup(device.spec.group)?.spec.subnet
  const { hint, pending, send } = useSend()
  if (!all) return null
  const { hardware_addresses: addresses, ip_address } = device.status
  const mine = all.filter((r) => addresses.includes(r.id))
  const keeps = addresses.length === 1 && mine.length === 0 && ip_address && subnet && inSubnet(ip_address, subnet)
  const keep = keeps && (
    <button
      type="button"
      {...blocked(hint)}
      aria-busy={pending ? true : undefined}
      onClick={() => send('keep', () => reserve(addresses[0], ip_address))}
      className={cx('text-sm font-semibold', hint ? 'cursor-not-allowed text-slate-400' : 'text-blue-600')}
    >
      Keep {ip_address}
      {pending && <Spinner className="ml-2" />}
    </button>
  )
  return (
    <Section title={addresses.length > 1 ? 'Reserved addresses' : 'Reserved address'} action={keep}>
      <div className="flex flex-col gap-2">
        {addresses.map((address) => {
          const reserved = mine.find((r) => r.id === address)
          return (
            <div key={address}>
              {addresses.length > 1 && <div className="px-1 pb-1 font-mono text-sm text-slate-500">{address}</div>}
              <InlineField
                label={addresses.length > 1 ? `Reserved address for ${address}` : 'Reserved address'}
                value={reserved?.spec.ip_address ?? ''}
                save={(ip) => (ip ? reserve(address, ip) : release(address))}
                optional
                whole
                placeholder="None"
              />
              {reserved && <Waits reserved={reserved} />}
            </div>
          )
        })}
      </div>
    </Section>
  )
}

/** Which access group the address waits for, while its device is in another. */
export function Waits({ reserved }: { reserved: ReservedAddress }) {
  const group = useGroup(reserved.status.group ?? '')?.spec.name
  if (reserved.status.in_use || !group) return null
  return <p className="px-1 pt-1 text-sm text-amber-700">Only in {group}</p>
}
