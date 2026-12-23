// The anomalies of an item of infrastructure, in its sheet (#151): where the network doesn't carry out
// the router's plan for it, each as a card outlined orange (needing attention, as its item, port or
// cable is drawn on the map), saying why and, where the router can tell, what would fix it. A
// limitation the household may live with has a button that names what accepting it keeps (#159,
// `status.keep`: "Keep apart by address only", "Leave them on one port"), which accepts it: its card
// goes, and the orange on the map with it. An accepted one isn't shown again; a rollback reopens
// it. A fault (a slow cable, VLAN settings that differ from the steps) has no button: it clears
// itself once the router no longer sees it.
//
// An item's anomalies are those on it or on one of its ports, and the one on the port it hangs off,
// which its own cable leaves from (several devices sharing it, behind an inferred switch, or a slow
// cable). A device's sheet shows those on the port it is alone on, its own cable's (DeviceAnomalies).
// The button is an outlined pill, as Confirm is: a sheet may hold several. While the page can't reach
// the router it is grayed out (ui/send.ts), and a tapped one shows a spinner until the appliance has
// answered.
import { api, type Anomaly, type Device, type Infrastructure, type Schemas } from '../api/client'
import { useLive } from '../api/live'
import { write } from '../api/write'
import { blocked, useSend } from '../ui/send'
import { Spinner } from '../ui/Spinner'

/** The anomalies the owner hasn't accepted that belong in `item`'s sheet. */
export function anomaliesOf(item: Infrastructure, anomalies: Anomaly[], links: Schemas['Link'][]): Anomaly[] {
  // The port the item hangs off, where its own cable leaves from.
  const up = links.find((l) => l.status.ends[1]?.item === item.id)?.status.ends[0]
  return anomalies.filter(({ spec, status: { on } }) => {
    if (spec.accepted) return false
    if (on.item === item.id) return true
    return !!up && on.item === up.item && on.port != null && on.port === up.port
  })
}

/** The anomalies the owner hasn't accepted on each port `device` is alone on: its own cables' (#256). */
export function anomaliesOfDevice(device: Device, anomalies: Anomaly[]): Anomaly[] {
  const ports = device.status.attachment_points.map(({ at }) => at).filter((at) => at.port != null)
  return anomalies.filter(({ spec, status: { on } }) => !spec.accepted && ports.some((at) => on.item === at.item && on.port === at.port))
}

/** The kinds of anomaly that say only that a device isn't set up as the plan has it. */
const NOT_SET_UP: Schemas['AnomalyKind'][] = ['vlan_settings', 'management_vlan', 'dropped_vlan']

/** Whether `anomaly` says that a device isn't set up as the plan has it, which its hand-setup steps fix. */
export const isNotSetUp = ({ status }: Anomaly) => NOT_SET_UP.includes(status.kind)

/** Whether `anomaly` is a limitation the household may live with, rather than a fault: under an item's details, not over them (#364). */
export const isLimitation = ({ status }: Anomaly) => !!status.keep

/** Those of `item` that `show` picks; all of them unless given. */
export function ItemAnomalies({ item, show = () => true }: { item: Infrastructure; show?: (anomaly: Anomaly) => boolean }) {
  return <AnomalyCards anomalies={anomaliesOf(item, useLive('anomalies') ?? [], useLive('links') ?? []).filter(show)} />
}

export function DeviceAnomalies({ device }: { device: Device }) {
  return <AnomalyCards anomalies={anomaliesOfDevice(device, useLive('anomalies') ?? [])} />
}

/** A card for each of `anomalies`, with why, the fix and, for a limitation, the button that keeps it. */
function AnomalyCards({ anomalies }: { anomalies: Anomaly[] }) {
  const { hint, pending, send } = useSend()
  if (!anomalies.length) return null
  const accept = (id: string) => write(api.PATCH('/api/v1/anomalies/{id}', { params: { path: { id } }, body: { spec: { accepted: true } } }))
  return (
    <ul className="mt-4 space-y-3">
      {anomalies.map(({ id, status }) => (
        <li key={id} className="rounded-2xl border border-orange-300 bg-orange-50 p-4">
          <p id={`why-${id}`} className="font-medium text-orange-950">
            {status.why}
          </p>
          {status.fix && <p className="mt-1 text-sm text-orange-900">{status.fix}</p>}
          {status.keep && (
            <button
              type="button"
              {...blocked(hint)}
              aria-busy={pending === id || undefined}
              aria-describedby={`why-${id}`}
              onClick={(e) => {
                e.currentTarget.blur()
                send(id, () => accept(id))
              }}
              className="mt-3 flex items-center gap-1.5 rounded-full border border-blue-600 bg-white px-3 py-1 text-sm font-medium text-blue-700 aria-disabled:opacity-40"
            >
              {status.keep}
              {pending === id && <Spinner />}
            </button>
          )}
        </li>
      ))}
    </ul>
  )
}
