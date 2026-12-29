// Reserved addresses (#496): which devices a new one may be for, and the part of one the owner types.
import type { Device, ReservedAddress } from '../api/client'

/** A device to reserve an address for, by one of its hardware addresses. */
export type Choice = { hardware_address: string; label: string; device: Device }

/**
 * Every device, offline or not, at each of its hardware addresses that has no reserved address yet, by
 * name. A name several share comes with the hardware address.
 */
export function choices(devices: Device[], reserved: ReservedAddress[]): Choice[] {
  const taken = new Set(reserved.map((r) => r.id))
  const all = devices.flatMap((device) =>
    device.status.hardware_addresses.filter((a) => !taken.has(a)).map((hardware_address) => ({ hardware_address, label: device.spec.name, device })),
  )
  const shared = (label: string) => all.filter((c) => c.label === label).length > 1
  return all
    .map((c) => ({ ...c, label: shared(c.label) ? `${c.label} (${c.hardware_address})` : c.label }))
    .sort((a, b) => a.label.localeCompare(b.label))
}

/** Whether `address` is in `subnet`, written as `192.168.42.0/24`. */
export function inSubnet(address: string, subnet: string): boolean {
  const [network, prefix] = subnet.split('/')
  const bits = (ip: string) => ip.split('.').map((byte) => Number(byte).toString(2).padStart(8, '0')).join('')
  return bits(address).slice(0, Number(prefix)) === bits(network).slice(0, Number(prefix))
}

/** The part every address of `subnet` starts with, whole numbers only: `192.168.42.` of `192.168.42.0/24`. */
export function networkPart(subnet: string): string {
  const [network, prefix] = subnet.split('/')
  return network.split('.').slice(0, Math.floor(Number(prefix) / 8)).map((byte) => `${byte}.`).join('')
}

/** The address the owner means by what they typed after the network's part; a whole address, as one pasted, is itself. */
export function whole(typed: string, subnet: string): string {
  return typed.split('.').length === 4 ? typed : networkPart(subnet) + typed
}
