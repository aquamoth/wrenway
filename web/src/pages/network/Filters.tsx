// Which known devices the wiring scheme draws, above it: all, only those online, or only those
// offline, one choice of three; and one chip per access group, the Black hole's too, which hides its
// devices while it is off, and a switch or an access point apart in it (one in the Black hole, or one
// nobody trusted yet in Untrusted). A trusted switch or access point always stays, and what the web
// UI hides (devices/shown.ts) stays hidden. Each control's state is in itself (pressed or not),
// and the row scrolls sideways on a phone rather than wrapping, so nothing under it moves.
import { useGroups } from '../../groups/live'
import { lookOf } from '../../groups/look'
import { cx } from '../../ui/cx'
import type { Filter } from './scheme'

const SHOW: { show: Filter['show']; label: string }[] = [
  { show: 'all', label: 'All' },
  { show: 'online', label: 'Online' },
  { show: 'offline', label: 'Offline' },
]

export function Filters({ filter, onChange }: { filter: Filter; onChange: (filter: Filter) => void }) {
  const groups = useGroups() ?? []
  const toggle = (id: string) => {
    const hidden = new Set(filter.hidden)
    if (!hidden.delete(id)) hidden.add(id)
    onChange({ ...filter, hidden })
  }
  return (
    <div role="group" aria-label="Devices shown" className="-mx-4 flex gap-2 overflow-x-auto px-4 pb-3 text-sm whitespace-nowrap">
      <div className="flex shrink-0 rounded-full bg-white p-0.5 shadow-sm">
        {SHOW.map(({ show, label }) => (
          <button
            key={show}
            type="button"
            aria-pressed={filter.show === show}
            onClick={() => onChange({ ...filter, show })}
            className={cx('rounded-full px-3 py-1', filter.show === show ? 'bg-slate-800 text-white' : 'text-slate-600')}
          >
            {label}
          </button>
        ))}
      </div>
      {groups.map((group) => {
        const shown = !filter.hidden.has(group.id)
        const look = lookOf(group.id)
        return (
          <button
            key={group.id}
            type="button"
            aria-pressed={shown}
            onClick={() => toggle(group.id)}
            className={cx('shrink-0 rounded-full border px-2.5 py-1 font-medium', shown ? cx('border-transparent', look.pill) : 'border-slate-300 bg-transparent text-slate-400')}
          >
            <span aria-hidden="true">{look.icon} </span>
            {group.spec.name}
          </button>
        )
      })}
    </div>
  )
}
