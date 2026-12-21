// The links of an inferred switch, in its sheet (a hub with more than one port for a cable has its port
// panel, PortPanel.tsx, and one with a single port a "Connected to" row instead): one row per cable
// to another item, in port order, each with the item and port at the other end, and under it where the appliance worked it out from
// and the speed it runs at. The router's WAN port is the Internet's. Under them, how many devices are
// directly on it. Nothing shows while it has neither. On the Network tab the name at the other end
// follows the cable there (FollowLink.tsx).
//
// Links are only what the appliance worked out (#160): nobody confirms or changes one here. Where it
// can't tell this item's port, the row names none; where it can't tell the other end's, that end is
// the item alone. A switch or an access point no link reaches has no row for its way up: it shows
// once a reading tells where it is.
import type { Infrastructure, Schemas } from '../api/client'
import { useLive } from '../api/live'
import { plural } from '../ui/plural'
import { Section } from '../ui/Section'
import type { Follow, Target } from './follow'
import { FollowLink } from './FollowLink'

const SOURCE: Record<Schemas['LinkSource'], string> = {
  box_port: "Heard on the router's own port",
  lldp: 'From LLDP',
  forwarding_table: 'From a forwarding table',
  several_addresses: 'Several devices behind one port, no LLDP',
  wifi_client: 'Listed among its Wi-Fi clients',
}

/** A speed in Mbit/s, as people say it. */
export const speedText = (mbps: number) => (mbps >= 1000 ? `${mbps / 1000} Gbit/s` : `${mbps} Mbit/s`)

type Row = { key: string; port?: number | null; other: string; to?: Target; at?: number | null; about?: string }

export function ItemLinks({ item, follow }: { item: Infrastructure; follow?: Follow }) {
  const links = useLive('links') ?? []
  const infrastructure = useLive('infrastructure') ?? []
  const devices = useLive('devices') ?? []
  const name = (id: string) => infrastructure.find((i) => i.id === id)?.spec.name ?? id

  const rows: Row[] = item.status.ports.filter((p) => p.wan).map((p) => ({ key: 'wan', port: p.port, other: 'Internet' }))
  for (const { id, status } of links) {
    const [near, far] = status.ends
    const about = [SOURCE[status.source], status.speed_mbps ? speedText(status.speed_mbps) : undefined].filter(Boolean).join(' · ')
    if (near.item === item.id) rows.push({ key: id, port: near.port, other: name(far.item), to: { kind: 'item', id: far.item, port: far.port ?? undefined }, at: far.port, about })
    else if (far.item === item.id) rows.push({ key: id, port: far.port, other: name(near.item), to: { kind: 'item', id: near.item, port: near.port ?? undefined }, at: near.port, about })
  }
  rows.sort((a, b) => (a.port ?? Infinity) - (b.port ?? Infinity))
  const direct = devices.filter((d) => d.status.attachment_points.some(({ at }) => at.item === item.id)).length
  if (!rows.length && !direct) return null

  return (
    <Section title="Links">
      <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map((r) => (
          <li key={r.key} className="flex min-h-12 items-center gap-3 py-2">
            <div className="min-w-0 flex-1">
              <p className="flex gap-2">
                {r.port ? <span className="shrink-0 text-slate-500">Port {r.port}</span> : null}
                <span className="truncate font-medium">
                  {r.to ? <FollowLink to={r.to} follow={follow}>{r.other}</FollowLink> : r.other}
                  {r.at ? `, port ${r.at}` : null}
                </span>
              </p>
              {r.about && <p className="text-xs text-slate-500">{r.about}</p>}
            </div>
          </li>
        ))}
        {direct > 0 && <li className="py-2 text-slate-500">{plural(direct, 'device')} directly on it</li>}
      </ul>
    </Section>
  )
}
