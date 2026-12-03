// The dot that says whether something the household's network depends on is reachable: green, red,
// or grey while nobody can tell (docs/design/interaction.md, Lists). The dot is its state, so there
// is no status line. In the wiring scheme it sits before the name of the Internet, the router, and
// each switch and access point.
import { cx } from '../../ui/cx'

/** Whether something is reachable now, or `unknown` while this page can't tell. */
export type Reach = 'reachable' | 'unreachable' | 'unknown'

const DOT: Record<Reach, { color: string; label: string }> = {
  reachable: { color: 'bg-emerald-500', label: 'Reachable' },
  unreachable: { color: 'bg-red-500', label: 'Not reachable' },
  unknown: { color: 'bg-slate-300', label: 'Unknown' },
}

export function ReachDot({ reach }: { reach: Reach }) {
  const { color, label } = DOT[reach]
  return <span role="img" aria-label={label} className={cx('inline-block size-2.5 shrink-0 rounded-full', color)} />
}
