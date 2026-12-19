// An access point's Wi-Fi clients, in its sheet (#173, as the #161 prototype settled): under a small
// heading, one row per device online on its Wi-Fi (./clients.ts), with its icon, its name, its access
// group as a quiet mark, and its signal where the access point tells it. An extender on its Wi-Fi
// (#174) comes first, with its disc as the map draws it (#176) and "Extender" in place of a group. A tap follows to the
// device or the extender: the map moves there and the sheet switches to its. Nothing shows while none
// is online.
import type { ReactNode } from 'react'
import { useLive } from '../api/live'
import { DeviceSheet } from '../devices/DeviceSheet'
import { DeviceIcon } from '../devices/DeviceIcon'
import { Signal } from '../devices/Signal'
import { useGroups } from '../groups/live'
import { GroupIcon } from '../groups/GroupIcon'
import { useOpenSheet } from '../ui/sheets'
import { Section } from '../ui/Section'
import { extenders, wifiClients, wifiSignal } from './clients'
import type { Follow, Target } from './follow'
import { HubDisc } from '../pages/network/art'
import { itemNode } from '../pages/network/tree'
import { InfrastructureSheet } from './InfrastructureSheet'

export function WifiClients({ id, follow }: { id: string; follow?: Follow }) {
  const clients = wifiClients(id, useLive('devices') ?? [])
  const joined = extenders(id, useLive('infrastructure') ?? [], useLive('links') ?? [])
  const anomalies = useLive('anomalies') ?? []
  const groups = useGroups()
  const openSheet = useOpenSheet()
  if (!clients.length && !joined.length) return null
  // Off the map there is nowhere to move to: the client's sheet opens over this one.
  const go = (to: Target) =>
    follow ? follow(to) : openSheet((sheet) => (to.kind === 'device' ? <DeviceSheet id={to.id} {...sheet} /> : <InfrastructureSheet id={to.id} {...sheet} />))
  return (
    <Section title="Wi-Fi clients">
      <ul className="divide-y divide-slate-100 rounded-2xl bg-white shadow-sm">
        {joined.map(({ item, signal }) => (
          <Row key={`item:${item.id}`} icon={<HubDisc node={itemNode(item, anomalies)} label="Access point" size={32} />} name={item.spec.name} mark="Extender" signal={signal} onClick={() => go({ kind: 'item', id: item.id })} />
        ))}
        {clients.map((client) => (
          <Row
            key={`device:${client.id}`}
            icon={<DeviceIcon icon={client.spec.icon} os={client.status.likely_os} className="text-2xl text-slate-600" />}
            name={client.spec.name}
            mark={
              <>
                <GroupIcon id={client.spec.group} className="mr-1 inline-block align-[-0.125em]" />
                {groups?.find((g) => g.id === client.spec.group)?.spec.name ?? client.spec.group}
              </>
            }
            signal={wifiSignal(client, id)}
            onClick={() => go({ kind: 'device', id: client.id })}
          />
        ))}
      </ul>
    </Section>
  )
}

/** One client: its icon, its name, a quiet mark under it, and its signal at the right. */
function Row({ icon, name, mark, signal, onClick }: { icon: ReactNode; name: string; mark: ReactNode; signal?: number; onClick: () => void }) {
  return (
    <li>
      <button type="button" onClick={onClick} className="flex min-h-14 w-full items-center gap-3 px-4 py-2 text-left active:bg-slate-50">
        <span className="flex w-8 justify-center" aria-hidden="true">{icon}</span>
        <span className="min-w-0 flex-1">
          <span className="block truncate font-medium">{name}</span>
          <span className="block truncate text-xs text-slate-500">{mark}</span>
        </span>
        {signal !== undefined && <Signal dbm={signal} />}
      </button>
    </li>
  )
}
