// An access group's or a device's Sites row, on its sheet (#390): what was used the longest today. It
// opens its sites in a sheet over this one. A device has one while its group counts, and for as long as
// anything is kept of it, so it can be erased.
import type { Device, Group } from '../api/client'
import { useGroup } from '../groups/live'
import { useOpenSheet } from '../ui/sheets'
import { topText, type SitesOf } from './sites'
import { SitesSheet } from './SitesSheet'
import { useSites } from './useSites'

/** The access group nothing leaves: it has no sites. */
const BLACK_HOLE = 'black_hole'

export function GroupSites({ group }: { group: Group }) {
  return group.id === BLACK_HOLE ? null : <SitesRow of={{ kind: 'group', id: group.id }} on={group.spec.count_sites} />
}

export function DeviceSites({ device }: { device: Device }) {
  return <SitesRow of={{ kind: 'device', id: device.id }} on={!!useGroup(device.spec.group)?.spec.count_sites} />
}

function SitesRow({ of, on }: { of: SitesOf; on: boolean }) {
  const openSheet = useOpenSheet()
  const { used } = useSites(of, { period: 'day' }, on || of.kind === 'device')
  if (of.kind === 'device' && !on && !used?.kept_since) return null
  return (
    <button type="button" onClick={() => openSheet((sheet) => <SitesSheet of={of} {...sheet} />)} className="mt-2 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 py-2 text-left shadow-sm active:bg-slate-50">
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">Sites</span>
        <span className="block truncate text-sm text-slate-500 tabular-nums">{on || of.kind === 'device' ? (used ? topText(used) : '\u00a0') : 'Off'}</span>
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
