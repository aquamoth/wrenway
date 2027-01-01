// What the router knows of a switch or an access point, and how it is set up, as rows of its sheet
// (#364). Every state has the same first rows in the same places, so one changes in place: whether it
// is online and how it is set up (`setupLine`), the one row that tells a change under way
// ("Updating its ports…"). One with a single port, such as most access points (#173), says next where
// that leads, as a device's sheet does: "Connected to" the item and port its cable leads to, a link
// that follows the cable on the map (`follow`, which only the Network tab hands it), and the speed it
// runs at; an extender (#174), the access point whose Wi-Fi it joined, "over Wi-Fi", and the signal
// that one hears it at. Where the router can't tell how a switch or an access point is connected, which
// the map marks with a question mark, every sheet says so there: "Unknown".
//
// Its address opens its own settings page in a new tab, with the copy icon after it. One the router
// adopted, un-adopted since or not, has the user and the admin password it takes there, as one whose
// adoption failed after it may have been given one (#309).
import type { ReactNode } from 'react'
import { useLive } from '../api/live'
import type { Infrastructure } from '../api/client'
import { Signal } from '../devices/Signal'
import { Address } from '../ui/CopyButton'
import { cx } from '../ui/cx'
import { Section } from '../ui/Section'
import { Spinner } from '../ui/Spinner'
import { AdminPassword } from './AdminPassword'
import { connectedTo, onePort } from './connectedTo'
import { firmwareRows, guardRow, wifiRows } from './details'
import type { Follow } from './follow'
import { FollowLink } from './FollowLink'
import { speedText } from './ItemLinks'
import { setupLine, stageOf, type SetupLine } from './stage'
import { settingsPage } from './trust'

export function Details({ item, follow }: { item: Infrastructure; follow?: Follow }) {
  const infrastructure = useLive('infrastructure') ?? []
  const links = useLive('links')
  const { adoption, ip_address, model, hardware_address, online } = item.status
  const stage = stageOf(item)
  const adopted = stage === 'adopted' || stage === 'unadopted'
  const rows: [string, ReactNode][] = [
    ['State', online ? 'Online' : 'Offline'],
    ['Setup', <Line line={setupLine(item)} />],
  ]
  const up = connectedTo(item.id, links ?? [])
  if (links && !up) rows.push(['Connected to', 'Unknown'])
  if (up && onePort(item)) {
    const to = (
      <FollowLink to={{ kind: 'item', id: up.item, port: up.port }} follow={follow}>
        {infrastructure.find((i) => i.id === up.item)?.spec.name ?? up.item}
      </FollowLink>
    )
    rows.push(['Connected to', up.wifi ? <>{to}, over Wi-Fi</> : up.port ? <>{to}, port {up.port}</> : to])
    if (up.speed) rows.push(['Speed', speedText(up.speed)])
    if (up.signal !== undefined && online) rows.push(['Signal', <Signal dbm={up.signal} />])
  }
  for (const { label, value } of wifiRows(item)) rows.push([label, <Line line={value} />])
  rows.push(['Model', model ?? '—'])
  for (const { label, value } of firmwareRows(item)) rows.push([label, <Line line={value} />])
  rows.push(['Address', ip_address ? <SettingsPage address={ip_address} page={settingsPage(item)} /> : '—'])
  if (adopted && adoption?.user) rows.push(['User', <code aria-label="User" className="font-mono">{adoption.user}</code>])
  if (adopted || adoption?.recovery_password_available) rows.push(['Admin password', <AdminPassword id={item.id} />])
  rows.push(['Hardware address', hardware_address ?? '—'])
  if (stage === 'adopted' && adoption) {
    const { label, value } = guardRow(adoption)
    rows.push([label, <Line line={value} />])
  }
  return <DetailList rows={rows} />
}

/** Rows of a label and its value, under "Details". */
export function DetailList({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <Section title="Details">
      <dl className="divide-y divide-slate-100 rounded-2xl bg-white px-4 py-1 text-sm shadow-sm">
        {rows.map(([label, value]) => (
          <div key={label} className="flex justify-between gap-4 py-2">
            <dt className="shrink-0 text-slate-500">{label}</dt>
            <dd className="min-w-0 truncate font-medium">{value}</dd>
          </div>
        ))}
      </dl>
    </Section>
  )
}

/** Its address, which opens its own settings page. */
function SettingsPage({ address, page }: { address: string; page?: string }) {
  return (
    <Address address={address}>
      <a href={page} target="_blank" rel="noopener noreferrer" className="text-blue-600">
        {address}
      </a>
    </Address>
  )
}

const TONE = { plain: '', good: 'text-emerald-700', busy: 'text-slate-600', bad: 'text-orange-700' } satisfies Record<SetupLine['tone'], string>

function Line({ line }: { line: SetupLine }) {
  return (
    <span role="status" className={cx(TONE[line.tone])}>
      {line.tone === 'busy' && <Spinner className="mr-2" />}
      {line.text}
    </span>
  )
}
