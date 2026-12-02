// One row of the Network tab: something the household's network depends on, its icon and name, and a
// dot at the end that says whether it is reachable: green, red, or grey while nobody can tell. The
// dot is its state, so there is no status line. A row that opens something (the Router, which shows
// the Settings tab) has a chevron after the dot; one that opens nothing has none.
import { cx } from '../../ui/cx'

/** Whether something is reachable now, or `unknown` while this page can't tell. */
export type Reach = 'reachable' | 'unreachable' | 'unknown'

const DOT: Record<Reach, { color: string; label: string }> = {
  reachable: { color: 'bg-emerald-500', label: 'Reachable' },
  unreachable: { color: 'bg-red-500', label: 'Not reachable' },
  unknown: { color: 'bg-slate-300', label: 'Unknown' },
}

export function ReachableRow({ icon, name, reach, onOpen }: { icon: string; name: string; reach: Reach; onOpen?: () => void }) {
  const { color, label } = DOT[reach]
  const content = (
    <>
      <span className="w-8 text-center text-2xl" aria-hidden="true">{icon}</span>
      <span className="min-w-0 flex-1 truncate font-medium">{name}</span>
      <span role="img" aria-label={label} className={cx('mr-1 size-2.5 shrink-0 rounded-full', color)} />
    </>
  )
  return (
    <li>
      {onOpen ? (
        <button type="button" onClick={onOpen} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
          {content}
          <span className="text-xl text-slate-300" aria-hidden="true">›</span>
        </button>
      ) : (
        <div className="flex min-h-14 items-center gap-3 py-2">{content}</div>
      )}
    </li>
  )
}
