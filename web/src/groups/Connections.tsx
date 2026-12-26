// Which access group may connect to which (#454): a grid with a column for each group that connects and a row
// for each thing it may connect to (./connections.ts). The whole grid is a sheet, opened from the Family tab,
// and a group's own sheet shows its one column, looking the same. A check works one way, and applies as it is
// tapped. The router's row is the management access: a change there opens the confirm window, as anywhere.
//
// The grid is drawn a column at a time, since each column is one group's to save: quick taps in it build on
// each other (ui/pending.ts). Every cell of a row is as high as the row's name, so they line up. The names
// stay put on the left while the columns scroll under a thumb.
import type { ReactNode } from 'react'
import { api, type Group } from '../api/client'
import { write } from '../api/write'
import { Icon } from '../icons/Icon'
import { BottomSheet } from '../ui/BottomSheet'
import { cx } from '../ui/cx'
import { usePending } from '../ui/pending'
import { Section } from '../ui/Section'
import { useSend } from '../ui/send'
import { useOpenSheet, type SheetProps } from '../ui/sheets'
import { Tick } from '../ui/Tick'
import { allowed, connecting, locked, may, reachOf, targets, type Reach, type Target } from './connections'
import { GroupIcon } from './GroupIcon'
import { useGroups } from './live'
import { CONNECTION_ICONS } from './look'

const ROW = 'flex h-12 items-center border-t border-slate-100'
const HEAD = 'h-16'

const keyOf = (target: Target) => (target.kind === 'group' ? target.id : `the ${target.kind}`)

/** What a row is called: a group by its name. */
function nameOf(groups: Group[], target: Target): string {
  if (target.kind === 'internet') return 'Internet'
  if (target.kind === 'router') return 'Router'
  return groups.find((group) => group.id === target.id)?.spec.name ?? ''
}

/** The Family tab's row that opens the whole grid. */
export function ConnectionsRow() {
  const openSheet = useOpenSheet()
  return (
    <button type="button" onClick={() => openSheet((sheet) => <ConnectionsSheet {...sheet} />)} className="mt-3 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-white px-4 py-2 text-left shadow-sm active:bg-slate-50">
      <span className="min-w-0 flex-1 font-semibold">Connections</span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}

function ConnectionsSheet({ open, onClose }: SheetProps) {
  const groups = useGroups()
  if (!groups) return null
  return (
    <BottomSheet open={open} onClose={onClose} label="Connections" wide>
      <h2 className="mb-4 px-1 text-xl font-semibold">Connections</h2>
      <div className="flex overflow-x-auto rounded-2xl bg-white shadow-sm">
        <Names groups={groups} className="sticky left-0 z-20 w-32 shrink-0 border-r border-slate-100 bg-white pl-3" head={<span className="pb-2 text-xs text-slate-500">May connect to</span>} />
        {connecting(groups).map((group) => (
          <Column
            key={group.id}
            groups={groups}
            group={group}
            className="min-w-18 flex-1"
            head={
              <span className="flex w-full flex-col items-center gap-1 px-1 pb-2">
                <GroupIcon id={group.id} className="text-xl text-slate-600" />
                <span className="w-full truncate text-center text-xs font-semibold">{group.spec.name}</span>
              </span>
            }
          />
        ))}
      </div>
    </BottomSheet>
  )
}

/** One group's column of the grid, on its own sheet. The Black hole has none. */
export function GroupConnections({ group }: { group: Group }) {
  const groups = useGroups()
  if (!groups || !connecting([group]).length) return null
  return (
    <Section title="May connect to">
      <div className="flex rounded-2xl bg-white shadow-sm">
        <Names groups={groups} className="min-w-0 flex-1 pl-4" />
        <Column groups={groups} group={group} className="w-18 shrink-0" />
      </div>
    </Section>
  )
}

/** The rows' names, down the left. */
function Names({ groups, head, className }: { groups: Group[]; head?: ReactNode; className: string }) {
  return (
    <div className={className} aria-hidden="true">
      {head && <div className={cx(HEAD, 'flex items-end')}>{head}</div>}
      {targets(groups).map((target) => (
        <div key={keyOf(target)} className={cx(ROW, 'gap-2 pr-2', !head && 'first:border-t-0')}>
          {target.kind === 'group' ? <GroupIcon id={target.id} className="shrink-0 text-slate-600" /> : <Icon fallback={CONNECTION_ICONS[target.kind]} className="shrink-0 text-slate-600" />}
          <span className="truncate">{nameOf(groups, target)}</span>
        </div>
      ))}
    </div>
  )
}

/** What one group may connect to, a cell for each row, saved as it is tapped. */
function Column({ groups, group, head, className }: { groups: Group[]; group: Group; head?: ReactNode; className: string }) {
  const { hint } = useSend()
  const save = async (spec: Reach) => !(await write(api.PATCH('/api/v1/groups/{id}', { params: { path: { id: group.id } }, body: { spec } }))).refusal
  const [reach, change] = usePending(reachOf(group), save)
  return (
    <div role="group" aria-label={`${group.spec.name} may connect to`} className={className}>
      {head && <div className={cx(HEAD, 'flex items-end')}>{head}</div>}
      {targets(groups).map((target) => (
        <div key={keyOf(target)} className={cx(ROW, !head && 'first:border-t-0')}>
          <Tick
            label={nameOf(groups, target)}
            on={may(group.id, reach, target)}
            hint={locked(groups, group.id, target) ?? hint}
            onChange={(on) => change((reach) => allowed(reach, target, on))}
          />
        </div>
      ))}
    </div>
  )
}
