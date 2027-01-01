// An access point's Wi-Fi clients (plain logic, no drawing), for its sheet (#173): the devices on its
// Wi-Fi rather than a port of it, by name, so a row stays where it is while signals change. Only those
// online: one gone offline may be gone for good, or turn up on another access point at any second. An
// extender on its Wi-Fi (#174) is listed too, by the link over its Wi-Fi, with its signal.
import type { Device, Infrastructure, Schemas } from '../api/client'

/** A device's place on the Wi-Fi of the access point `id`, one of the places it is on (#256), if it is there; not one only drawn there while the appliance can't tell where it is (`unknown`). */
const onWifiOf = (device: Device, id: string) => device.status.attachment_points.find(({ at, unknown }) => at.item === id && at.port == null && !unknown)

/** The devices online on the Wi-Fi of the access point `id`, by name, those on the network elsewhere too (#256). */
export function wifiClients(id: string, devices: Device[]): Device[] {
  return devices.filter((d) => d.status.online && onWifiOf(d, id)).sort((a, b) => a.spec.name.localeCompare(b.spec.name))
}

/** The signal the access point `id` hears `device` at on its Wi-Fi, where it tells. */
export const wifiSignal = (device: Device, id: string): number | undefined => onWifiOf(device, id)?.signal_dbm ?? undefined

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
