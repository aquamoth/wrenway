// An item of infrastructure's links, in its sheet: one row per port with a cable to another item,
// in port order, each with the item and port at the other end, and under it where the appliance
// worked it out from and the speed it runs at. The router's WAN port is the Internet's. Under them,
// how many devices are directly on it. Nothing shows while it has neither.
//
// The owner walks the network and confirms or corrects each link (#149): a link nobody confirmed
// has **Confirm**, and every link has **Change**, which opens the sheet that picks the other end's
// item and port (LinkEndSheet), keeping this item's end. A switch or an access point no link reaches
// has a row for its way up all the same, "Not known", with Change, so a link the appliance couldn't
// see can be set by hand. An inferred switch's own end can't be moved (the appliance works it out
// from what it hears), so its sheet offers Confirm only; the item it hangs off offers Change. Once
// confirmed, Confirm is gone: the cable in the scheme is no longer dashed. While the page can't reach
// the router Confirm is grayed out (ui/send.ts), and a tapped Confirm shows a spinner until the
// appliance has answered.
import { api, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { blocked, useSend } from '../ui/send'
import { plural } from '../ui/plural'
import { Section } from '../ui/Section'
import { useOpenSheet } from '../ui/sheets'
import { Spinner } from '../ui/Spinner'
import { LinkEndSheet, type Stays } from './LinkEndSheet'

const SOURCE: Record<Schemas['LinkSource'], string> = {
  box_port: "Heard on the router's own port",
  lldp: 'From LLDP',
  forwarding_table: 'From a forwarding table',
  several_addresses: 'Several devices behind one port, no LLDP',
  by_hand: 'Set by hand',
}

/** A speed in Mbit/s, as people say it. */
export const speedText = (mbps: number) => (mbps >= 1000 ? `${mbps / 1000} Gbit/s` : `${mbps} Mbit/s`)

type Row = { key: string; port?: number | null; other: string; about?: string; confirm?: string; stays?: Stays }

export function ItemLinks({ item }: { item: Infrastructure }) {
  const links = useLive('links') ?? []
  const infrastructure = useLive('infrastructure') ?? []
  const devices = useLive('devices') ?? []
  const openSheet = useOpenSheet()
  const { hint, pending, send } = useSend()
  const name = (id: string) => infrastructure.find((i) => i.id === id)?.spec.name ?? id
  const at = (id: string, port?: number | null) => (port ? `${name(id)}, port ${port}` : name(id))
  // An inferred switch's end stays the appliance's to work out.
  const movable = item.spec.kind !== 'inferred_switch'

  const rows: Row[] = item.status.ports.filter((p) => p.wan).map((p) => ({ key: 'wan', port: p.port, other: 'Internet' }))
  let up = false
  for (const { id, spec, status } of links) {
    const [near, far] = status.ends
    const about = [SOURCE[status.source], status.speed_mbps ? speedText(status.speed_mbps) : undefined].filter(Boolean).join(' · ')
    const confirm = spec.confirmed ? undefined : id
    if (near.item === item.id) rows.push({ key: id, port: near.port, other: at(far.item, far.port), about, confirm, stays: movable ? { end: near, as: 'near' } : undefined })
    else if (far.item === item.id) {
      up = true
      rows.push({ key: id, port: far.port, other: at(near.item, near.port), about, confirm, stays: movable ? { end: far, as: 'far' } : undefined })
    }
  }
  // A switch or an access point hangs off one link: where none reaches it, its way up isn't known.
  if (!up && (item.spec.kind === 'switch' || item.spec.kind === 'access_point')) {
    rows.push({ key: 'up', other: 'Not known', stays: { end: { item: item.id, port: null }, as: 'far' } })
  }
  rows.sort((a, b) => (a.port ?? Infinity) - (b.port ?? Infinity))
  const direct = devices.filter((d) => d.status.attachment_point?.item === item.id).length
  if (!rows.length && !direct) return null

  const confirm = (id: string) => write(api.PATCH('/api/v1/links/{id}', { params: { path: { id } }, body: { spec: { confirmed: true } } }))
  const change = (stays: Stays) => openSheet((sheet) => <LinkEndSheet stays={stays} {...sheet} />)

  return (
    <Section title="Links">
      <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map((r) => (
          <li key={r.key} className="flex min-h-12 items-center gap-3 py-2">
            <div className="min-w-0 flex-1">
              <p className="flex gap-2">
                <span className="shrink-0 text-slate-500">{r.port ? `Port ${r.port}` : r.key === 'up' ? 'Uplink' : 'Unknown port'}</span>
                <span className="truncate font-medium">{r.other}</span>
              </p>
              {r.about && <p className="text-xs text-slate-500">{r.about}</p>}
            </div>
            {r.confirm && (
              <button
                type="button"
                {...blocked(hint)}
                aria-busy={pending === r.key || undefined}
                onClick={(e) => {
                  e.currentTarget.blur()
                  const id = r.confirm!
                  send(r.key, () => confirm(id))
                }}
                className="flex shrink-0 items-center gap-1.5 rounded-full border border-blue-600 px-3 py-1 font-medium text-blue-700 aria-disabled:opacity-40"
              >
                Confirm
                {pending === r.key && <Spinner />}
              </button>
            )}
            {r.stays && (
              <button type="button" onClick={() => change(r.stays!)} className="shrink-0 py-1 font-medium text-blue-600">
                Change
              </button>
            )}
          </li>
        ))}
        {direct > 0 && <li className="py-2 text-slate-500">{plural(direct, 'device')} directly on it</li>}
      </ul>
    </Section>
  )
}
