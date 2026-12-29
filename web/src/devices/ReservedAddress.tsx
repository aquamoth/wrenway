// The address reserved for a device (#496), on its sheet: an inline field, empty while there is none, one
// for each of its hardware addresses when it has several. The network's part of the address, its access
// group's, stands in front of it, so only the rest is typed. Emptied, the address is no longer reserved.
// While there is none, "Keep 192.168.42.17" beside the title reserves the one the device has now, once that
// is one of its group's. While the device is in another group than its reserved address is for, the field is
// empty, for an address in the group it is in now, and the one there is stands under it.
import { api, type Device, type ReservedAddress } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { useGroup } from '../groups/live'
import { cx } from '../ui/cx'
import { InlineField } from '../ui/InlineField'
import { Section } from '../ui/Section'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'
import { inSubnet, networkPart, whole } from './reserved'

/** Reserves `ip_address` for `id`, a hardware address; true once the appliance took it. */
export const reserve = async (id: string, ip_address: string) => !(await write(api.PUT('/api/v1/reserved-addresses/{id}', { params: { path: { id } }, body: { spec: { ip_address } } }))).refusal

/** Reserves none for it any longer. */
export const release = async (id: string) => !(await write(api.DELETE('/api/v1/reserved-addresses/{id}', { params: { path: { id } } }))).refusal

export function DeviceReservedAddress({ device }: { device: Device }) {
  const all = useLive('reserved_addresses')
  const subnet = useGroup(device.spec.group)?.spec.subnet
  const { hint, pending, send } = useSend()
  if (!all || !subnet) return null
  const { hardware_addresses: addresses, ip_address } = device.status
  const mine = all.filter((r) => addresses.includes(r.id))
  const keeps = addresses.length === 1 && mine.length === 0 && ip_address && inSubnet(ip_address, subnet)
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
          const label = addresses.length > 1 ? `Reserved address for ${address}` : 'Reserved address'
          return (
            <div key={address}>
              {addresses.length > 1 && <div className="px-1 pb-1 font-mono text-sm text-slate-500">{address}</div>}
              <ReservedAddressField id={address} label={label} subnet={subnet} ip={reserved?.status.in_use ? reserved.spec.ip_address : undefined} optional />
              {reserved && !reserved.status.in_use && <Elsewhere reserved={reserved} />}
            </div>
          )
        })}
      </div>
    </Section>
  )
}

/** The address reserved for the hardware address `id` in `subnet`, by what comes after the network's part; none while `ip` is undefined. */
export function ReservedAddressField({ id, label, subnet, ip, optional }: { id: string; label: string; subnet: string; ip: string | undefined; optional: boolean }) {
  const network = networkPart(subnet)
  return (
    <InlineField
      // Another network's is another field: what was typed for the last one is no part of it.
      key={subnet}
      label={label}
      prefix={network}
      value={ip?.slice(network.length) ?? ''}
      save={(typed) => (typed ? reserve(id, whole(typed, subnet)) : release(id))}
      optional={optional}
      whole
      inputMode={onlyNumber(network)}
    />
  )
}

/** The keyboard for the rest of an address: digits alone, unless a dot comes in it too. */
export const onlyNumber = (network: string) => (network.split('.').length === 4 ? ('numeric' as const) : undefined)

/** The reserved address of a device that is in another group than the address is for. */
export function Elsewhere({ reserved }: { reserved: ReservedAddress }) {
  const group = useGroup(reserved.status.group ?? '')?.spec.name
  return <p className="px-1 pt-1 text-sm text-amber-700">{reserved.spec.ip_address} only in {group}</p>
}
