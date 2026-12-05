// An access point's Wi-Fi clients (plain logic, no drawing), for its sheet (#173): the devices on its
// Wi-Fi rather than a port of it, by name, so a row stays where it is while signals change. Only those
// online: one gone offline may be gone for good, or turn up on another access point at any second. An
// extender on its Wi-Fi (#174) is listed too, by the link over its Wi-Fi, with its signal.
import type { Device, Infrastructure, Schemas } from '../api/client'

/** The devices online on the Wi-Fi of the access point `id`, by name. */
export function wifiClients(id: string, devices: Device[]): Device[] {
  return devices
    .filter(({ status: { online, attachment_point: at } }) => online && at?.item === id && at.port == null)
    .sort((a, b) => a.spec.name.localeCompare(b.spec.name))
}

/** An extender on an access point's Wi-Fi, with the signal the access point hears it at. */
export type Extender = { item: Infrastructure; signal?: number }

/** The extenders online on the Wi-Fi of the access point `id`: the far ends of its links over Wi-Fi, by name. */
export function extenders(id: string, infrastructure: Infrastructure[], links: Schemas['Link'][]): Extender[] {
  return links
    .filter(({ status }) => status.source === 'wifi_client' && status.ends[0]?.item === id)
    .flatMap(({ status }) => {
      const item = infrastructure.find((i) => i.id === status.ends[1]?.item)
      return item?.status.online ? [{ item, ...(status.signal_dbm != null && { signal: status.signal_dbm }) }] : []
    })
    .sort((a, b) => a.item.spec.name.localeCompare(b.item.spec.name))
}
