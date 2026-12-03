// PROTOTYPE (#140), throwaway: the bottom sheet an item of the wiring scheme opens. Same for every
// variant: its links (confirm or change), its anomaly (accept), and a reported switch's hand-setup
// steps worked out from its links.
import { BottomSheet } from '../../ui/BottomSheet'
import type { Attach, Item } from './data'
import { GROUPS, ROUTER, deviceCount, index } from './data'

const { parent } = index(ROUTER)

export type Marks = { accepted: Set<string>; confirmed: Set<string>; accept: (key: string) => void; confirm: (id: string) => void }

export function Details({ item, onClose, marks, onFocus }: { item: Item | null; onClose: () => void; marks: Marks; onFocus?: (item: Item) => void }) {
  return (
    <BottomSheet open={!!item} onClose={onClose} label={item?.name ?? ''} actions={item && onFocus && item.kind !== 'device' ? [{ label: 'Show its neighbours', leaves: true, onClick: () => onFocus(item) }] : undefined}>
      {item && <Content item={item} marks={marks} />}
    </BottomSheet>
  )
}

function Content({ item, marks }: { item: Item; marks: Marks }) {
  const up = parent.get(item.id)
  const where = up ? `${up.item.name}${up.attach.port ? `, port ${up.attach.port}` : ' Wi-Fi'}` : undefined
  return (
    <div className="space-y-4 pt-1">
      <div>
        <h2 className="text-xl font-bold">{item.kind === 'inferred' ? 'Inferred switch' : item.name}</h2>
        <p className="text-sm text-slate-500">
          {item.kind === 'device' ? where : item.kind === 'inferred' ? `${item.name} behind ${where}` : [item.modelName, item.reported ? 'Reported' : undefined].filter(Boolean).join(' · ')}
        </p>
      </div>
      {item.kind === 'device' && <DeviceInfo item={item} up={up?.attach} />}
      {item.kind === 'inferred' && <p className="text-sm text-slate-600">Several devices answer behind this port, and nothing there says what it is: an unmanaged switch, or a computer running virtual machines.</p>}
      {item.anomaly && <AnomalyCard keyName={`item:${item.id}`} anomaly={item.anomaly} marks={marks} />}
      {up?.attach.anomaly && <AnomalyCard keyName={`link:${item.id}`} anomaly={up.attach.anomaly} marks={marks} />}
      {item.kind !== 'device' && <Links item={item} up={up} marks={marks} />}
      {item.kind === 'switch' && item.reported && <Steps item={item} />}
    </div>
  )
}

function DeviceInfo({ item, up }: { item: Item; up?: Attach }) {
  const group = GROUPS[item.group ?? 'untrusted']
  const strong = up?.port !== undefined && !up.anomaly
  return (
    <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-4 shadow-sm">
      <li className="flex min-h-12 items-center justify-between">
        <span>Access group</span>
        <span className="rounded-full px-2.5 py-0.5 text-sm text-white" style={{ background: group.color }}>
          {group.icon} {group.name}
        </span>
      </li>
      <li className="flex min-h-12 items-center justify-between">
        <span>Separation</span>
        <span className="text-slate-500">{strong ? 'Strong' : 'Weak'}</span>
      </li>
    </ul>
  )
}

function AnomalyCard({ keyName, anomaly, marks }: { keyName: string; anomaly: { why: string; fix?: string }; marks: Marks }) {
  if (marks.accepted.has(keyName)) return <p className="text-sm text-slate-500">Accepted as this household's setup.</p>
  return (
    <div className="rounded-2xl border border-orange-300 bg-orange-50 p-4">
      <p className="font-medium text-orange-900">{anomaly.why}</p>
      {anomaly.fix && <p className="mt-1 text-sm text-orange-800">{anomaly.fix}</p>}
      <button type="button" onClick={() => marks.accept(keyName)} className="mt-3 rounded-full border border-orange-400 px-4 py-1.5 text-sm font-medium text-orange-900">
        Accept
      </button>
    </div>
  )
}

function Links({ item, up, marks }: { item: Item; up?: { item: Item; attach: Attach }; marks: Marks }) {
  const rows: { key: string; text: string; source?: string; unconfirmed?: boolean }[] = []
  if (item.kind === 'router') rows.push({ key: 'wan', text: `Port ${item.wan} · WAN → Internet` })
  if (up) rows.push({ key: item.id, text: `${up.attach.uplink ? `Port ${up.attach.uplink}` : 'Uplink'} → ${up.item.name}${up.attach.port ? ` port ${up.attach.port}` : ''}`, source: up.attach.source, unconfirmed: up.attach.unconfirmed })
  for (const a of item.children) {
    if (a.item.kind === 'device' || a.wifi || !a.port) continue
    rows.push({ key: a.item.id, text: `Port ${a.port} → ${a.item.kind === 'inferred' ? `inferred switch (${a.item.name})` : a.item.name}`, source: a.source, unconfirmed: a.unconfirmed })
  }
  const devices = item.kind === 'inferred' || item.kind === 'ap' ? item.children.length : deviceCount(item) - item.children.filter((a) => a.item.kind !== 'device').reduce((n, a) => n + deviceCount(a.item), 0)
  return (
    <section>
      <h3 className="mb-1.5 text-sm font-semibold text-slate-500">Links</h3>
      <ul className="divide-y divide-slate-100 rounded-2xl bg-white px-4 shadow-sm">
        {rows.map((r) => {
          const open = r.unconfirmed && !marks.confirmed.has(r.key)
          return (
            <li key={r.key} className="flex min-h-12 items-center gap-2 py-2">
              <span className="min-w-0 flex-1">
                {r.text}
                {r.source && <span className="block text-xs text-slate-400">from {r.source}</span>}
              </span>
              {open ? (
                <button type="button" onClick={() => marks.confirm(r.key)} className="rounded-full bg-blue-600 px-3 py-1 text-sm font-medium text-white">
                  Confirm
                </button>
              ) : (
                <button type="button" className="text-sm text-blue-600">Change</button>
              )}
            </li>
          )
        })}
        {devices > 0 && <li className="flex min-h-12 items-center text-slate-500">{devices} devices directly on it</li>}
      </ul>
    </section>
  )
}

function Steps({ item }: { item: Item }) {
  const trunks = [1, ...item.children.filter((a) => a.port && (a.item.kind === 'switch' || a.item.kind === 'ap')).map((a) => a.port!)]
  return (
    <details className="rounded-2xl bg-white px-4 py-3 shadow-sm">
      <summary className="font-medium">Hand-setup steps</summary>
      <ol className="mt-2 list-decimal space-y-1 pl-5 text-sm text-slate-600">
        <li>Ports {trunks.join(', ')}: trunk. The LAN untagged, VLANs 10, 20, 30, 40 and 50 tagged.</li>
        <li>Every other port: MAC authentication (MAB) against the router, 192.168.77.1, with the secret shown here.</li>
        <li>RADIUS Disconnect (CoA) on, from the router.</li>
      </ol>
    </details>
  )
}
