// An access point's Wi-Fi clients (plain logic, no drawing), for its sheet (#173): the devices on its
// Wi-Fi rather than a port of it, by name, so a row stays where it is while signals change. Only those
// online: one gone offline may be gone for good, or turn up on another access point at any second.
import type { Device } from '../api/client'

/** The devices online on the Wi-Fi of the access point `id`, by name. */
export function wifiClients(id: string, devices: Device[]): Device[] {
  return devices
    .filter(({ status: { online, attachment_point: at } }) => online && at?.item === id && at.port == null)
    .sort((a, b) => a.spec.name.localeCompare(b.spec.name))
}
