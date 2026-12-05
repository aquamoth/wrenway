// A switch's or an access point's way up (plain logic, no drawing), for its sheet (#173): one with a
// single port, such as most access points, has no port panel, so its sheet reads like a device's,
// "Connected to" the item and port nearer the router, with the speed its cable runs at; an extender's
// (#174) is the access point whose Wi-Fi it joined, with the signal that one hears it at.
import type { Infrastructure, Schemas } from '../api/client'

/** Whether it has one cable port at most: an access point's radio (`wifi`) is no port. */
export const onePort = (item: Infrastructure) => item.status.ports.filter((p) => !p.wifi).length <= 1

/** Where an item's way up leads: the item nearer the router, its port, and the speed the cable runs at, where the router can tell them; or over that item's Wi-Fi, with its signal. */
export type ConnectedTo = { item: string; port?: number; speed?: number; wifi?: true; signal?: number }

/** The link `id` is the far end of, from the end nearer the router; none where no link reaches it. */
export function connectedTo(id: string, links: Schemas['Link'][]): ConnectedTo | undefined {
  const link = links.find((l) => l.status.ends[1]?.item === id)
  const near = link?.status.ends[0]
  if (!link || !near) return undefined
  if (link.status.source === 'wifi_client') return { item: near.item, wifi: true, ...(link.status.signal_dbm != null && { signal: link.status.signal_dbm }) }
  return { item: near.item, ...(near.port != null && { port: near.port }), ...(link.status.speed_mbps != null && { speed: link.status.speed_mbps }) }
}
