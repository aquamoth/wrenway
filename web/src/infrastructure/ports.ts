// What is on each port of a hub, for its sheet's port panel (#172, as the #161 prototype settled):
// plain logic, no drawing. The router's sheet has the panel, and so has a switch's or an access
// point's with more than one port for a cable; an access point's radio is no port of the panel.
//
// On each port: the Internet (the router's WAN), the item at the other end of its link (at that end's
// port, where the router can tell it), the one device alone on it, or nothing (free). An inferred
// switch is named as the map names it, by how many devices are behind it. Links are only what the
// router worked out (#160). What the web UI hides (devices/shown.ts) is on no port: a device in
// Untrusted while it is offline. The map's filters don't count here: a port whose device the map
// leaves out is still in use.
//
// The panel opens on the port of the link toward the router (the router's on the Internet), else on
// the first port in use, so the line under it always says something and nothing moves. An anomaly the
// owner hasn't accepted is on the port it is on, and on the link toward the router's port the far
// end's too: its own cable's, as the sheet shows it.
import type { Anomaly, Device, Infrastructure, Schemas } from '../api/client'
import { isShown } from '../devices/shown'
import { speedSaid } from '../pages/network/speed'
import { BITS_IN, speedIn, type TrafficUnit } from '../ui/trafficUnit'
import { plural } from '../ui/plural'

/** What the sheet reads live, to say what is on each port. */
export type Live = { infrastructure: Infrastructure[]; links: Schemas['Link'][]; devices: Device[]; anomalies: Anomaly[] }

/** What is at the other end of a port. */
export type Far =
  | { kind: 'internet' }
  /** An item of infrastructure, the router included, at its port where the router can tell it. */
  | { kind: 'item'; id: string; name: string; port?: number }
  | { kind: 'device'; id: string; name: string }
  /** Several devices on one port, where the router has no inferred switch for them. */
  | { kind: 'devices'; count: number }

export type PortView = {
  port: number
  wan: boolean
  /** What is on it; none while it is free. */
  far?: Far
  /** Whether it has a link: as its item tells, else while what is on it is online. */
  linked: boolean
  /** Whether its item tells it has none, though something belongs on it: its cable was pulled, or the far end is off. */
  unplugged: boolean
  /** The speed it runs at, in Mbit/s, where the router can tell. */
  speed?: number
  /** Whether its link leads toward the router. */
  up: boolean
  /** Why, of an anomaly on it that the owner hasn't accepted. */
  anomaly?: string
  /** Its PoE, as its switch last told it (#237); none on a port without PoE. */
  poe?: Schemas['PortPoe']
  /** Its traffic in and out, in bits per second, between its switch's last two readings (#340). */
  traffic?: Traffic
}

export type Traffic = Schemas['PortTraffic']

/**
 * What a port carries against what its link can, for the line under the panel: its busier direction
 * over its speed, in `unit` ("37 / 1000 Mbit/s", "4.6 / 125 MB/s", "0.03 / 1000 Mbit/s"); its speed
 * alone ("1 Gbit/s") while its traffic isn't known, and its traffic alone while its speed isn't, but
 * nothing for a port with no speed that carries nothing, such as a free one.
 */
export function usageText(speed?: number, traffic?: Traffic, unit: TrafficUnit = 'Mbit/s'): string | undefined {
  if (!traffic) return speed ? speedSaid(speed) : undefined
  const busier = Math.max(traffic.in_bps, traffic.out_bps)
  if (!speed && !busier) return undefined
  const used = speedIn(busier, unit)
  return speed ? `${used} / ${Math.round((speed * 1e7) / BITS_IN[unit]) / 10} ${unit}` : `${used} ${unit}`
}

/** Whether an item's sheet has a port panel: the router's, and a switch's or an access point's with more than one port for a cable. */
export function hasPanel(item: Infrastructure): boolean {
  if (item.spec.kind === 'inferred_switch') return false
  return item.spec.kind === 'appliance' ? item.status.ports.some((p) => !p.wifi) : item.status.ports.filter((p) => !p.wifi).length > 1
}

/** Every port of a hub for a cable, in the order it lists them, and what is on each. */
export function portsOf(item: Infrastructure, live: Live): PortView[] {
  const shown = live.devices.filter(isShown)
  // Every place each device is on (#256).
  const placeAt = (d: Device, id: string, port?: number) => d.status.attachment_points.find(({ at }) => at.item === id && (port === undefined || at.port === port))
  const on = (id: string) => shown.filter((d) => placeAt(d, id))
  const named = (id: string): string => {
    const other = live.infrastructure.find((i) => i.id === id)
    if (other?.spec.kind === 'inferred_switch') return plural(on(id).length, 'device')
    return other?.spec.name ?? id
  }
  return item.status.ports
    .filter((p) => !p.wifi)
    .map(({ port, wan, connected, speed_mbps, poe, traffic }) => {
      const view: PortView = { port, wan, linked: false, unplugged: false, up: false }
      if (poe) view.poe = poe
      if (traffic) view.traffic = traffic
      const link = live.links.find(({ status: { ends } }) => ends.some((e) => e.item === item.id && e.port === port))
      const here = on(item.id).filter((d) => placeAt(d, item.id, port))
      if (wan) view.far = { kind: 'internet' }
      else if (link) {
        const [near, far] = link.status.ends
        const other = near.item === item.id && near.port === port ? far : near
        view.up = other === near
        view.far = { kind: 'item', id: other.item, name: named(other.item), ...(other.port != null && { port: other.port }) }
      } else if (here.length === 1) view.far = { kind: 'device', id: here[0].id, name: here[0].spec.name }
      else if (here.length > 1) view.far = { kind: 'devices', count: here.length }
      const alone = !wan && !link && here.length === 1 ? here[0] : undefined
      const speed = speed_mbps ?? link?.status.speed_mbps ?? (alone && placeAt(alone, item.id, port)?.link_speed_mbps)
      if (speed && connected !== false) view.speed = speed
      const { far } = view
      const online = far?.kind === 'item' ? live.infrastructure.find((i) => i.id === far.id)?.status.online : here.some((d) => d.status.online)
      view.linked = connected ?? (!!speed || wan || !!online)
      view.unplugged = connected === false && !!view.far
      // Its own port's, and on its link toward the router the far end's too: its own cable's, as its sheet shows it.
      const ends = [{ item: item.id, port }, ...(view.up ? [link!.status.ends[0]] : [])]
      const anomaly = live.anomalies.find(({ spec, status: { on } }) => !spec.accepted && on.port != null && ends.some((e) => e.item === on.item && e.port === on.port))
      if (anomaly) view.anomaly = anomaly.status.why
      return view
    })
}

/** The port a hub's panel opens on: its link's toward the router, the Internet's, the first in use, or the first. */
export function firstPort(ports: PortView[]): number | undefined {
  return (ports.find((p) => p.up) ?? ports.find((p) => p.wan) ?? ports.find((p) => p.far) ?? ports[0])?.port
}
