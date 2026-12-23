// Which known devices the network map draws, behind the funnel in the corner of the Network tab
// (#171): a tap opens a sheet with Online or All, one of two, and a switch per access group, the Black
// hole's too, which hides its devices while it is off, and a switch or an access point apart in it
// (one in the Black hole, or one nobody trusted yet in Untrusted). A trusted switch or access point
// always stays, and what the web UI hides (devices/shown.ts) stays hidden. The map starts at online
// devices only; while the filter is anything else, a dot on the funnel says so. There is no line
// saying what is filtered: each control's state is in itself.
import { useGroups } from '../../groups/live'
import { GroupIcon } from '../../groups/GroupIcon'
import { BottomSheet } from '../../ui/BottomSheet'
import { cx } from '../../ui/cx'
import { useOpenSheet, type SheetProps } from '../../ui/sheets'
import { Switch } from '../../ui/Switch'
import { setFilter, useFilter } from './filter'
import { filtersOn, type Filter } from './tree'

const SHOW: { show: Filter['show']; label: string }[] = [
  { show: 'online', label: 'Online' },
  { show: 'all', label: 'All' },
]

/** The funnel: opens the filters' sheet, with a dot on it while they differ from online devices only. */
export function Funnel() {
  const on = filtersOn(useFilter())
  const openSheet = useOpenSheet()
  return (
    <button
      type="button"
      aria-label={on ? 'Filters, changed' : 'Filters'}
      onClick={() => openSheet((sheet) => <FiltersSheet {...sheet} />)}
      className="relative flex size-11 shrink-0 items-center justify-center rounded-full bg-white text-slate-700 shadow-md active:bg-slate-50"
    >
      <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth={2} strokeLinejoin="round" aria-hidden="true">
        <path d="M3.5 5h17l-6.5 7.5V19l-4 1.5v-8z" />
      </svg>
      {on && <span aria-hidden="true" className="absolute top-1.5 right-1.5 size-2.5 rounded-full bg-blue-600 ring-2 ring-white" />}
    </button>
  )
}

function FiltersSheet({ open, onClose }: SheetProps) {
  const filter = useFilter()
  const groups = useGroups() ?? []
  const toggle = (id: string) => {
    const hidden = new Set(filter.hidden)
    if (!hidden.delete(id)) hidden.add(id)
    setFilter({ ...filter, hidden })
  }
  return (
    <BottomSheet open={open} onClose={onClose} label="Filters">
      <div role="group" aria-label="Devices shown" className="flex rounded-xl bg-slate-200 p-1">
        {SHOW.map(({ show, label }) => (
          <button
            key={show}
            type="button"
            aria-pressed={filter.show === show}
            onClick={() => setFilter({ ...filter, show })}
            className={cx('min-h-10 flex-1 rounded-lg font-semibold', filter.show === show ? 'bg-white shadow-sm' : 'text-slate-600')}
          >
            {label}
          </button>
        ))}
      </div>
      <div role="group" aria-label="Access groups shown" className="mt-4 divide-y divide-slate-100 rounded-2xl bg-white px-4 shadow-sm">
        {groups.map((group) => (
          <div key={group.id} className="flex min-h-12 items-center gap-3">
            <GroupIcon id={group.id} className="text-slate-600" />
            <span className="flex-1">{group.spec.name}</span>
            <Switch label={group.spec.name} on={!filter.hidden.has(group.id)} onChange={() => toggle(group.id)} />
          </div>
        ))}
      </div>
    </BottomSheet>
  )
}
