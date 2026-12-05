// One switch or access point, in a list (docs/design/interaction.md): its kind's icon, its name, a
// status line with where it stands (set up by hand and trusted, checked, or in the Black hole), and a
// chevron. A tap opens its bottom sheet.
import type { Infrastructure } from '../api/client'
import { cx } from '../ui/cx'

export const ICON = { switch: '🔀', access_point: '📡', appliance: '📦', inferred_switch: '🔀' } satisfies Record<Infrastructure['spec']['kind'], string>

/**
 * Whether an item of infrastructure is a switch or an access point the router found, which the owner sets
 * up by hand: not the router itself, nor an inferred switch, which the appliance works out.
 */
export const isSetUpByHand = (item: Infrastructure) => item.spec.kind === 'switch' || item.spec.kind === 'access_point'

/** Where a switch or an access point stands, as its status line says it, and whether that is settled (green). */
export function standing(item: Infrastructure): { text: string; settled: boolean } {
  if (item.spec.group === 'black_hole') return { text: 'Black hole', settled: false }
  if (item.spec.trusted) return { text: 'Reported', settled: true }
  if (item.status.check === 'passed') return { text: 'Checked, not trusted yet', settled: false }
  return { text: 'Needs setting up by hand', settled: false }
}

export function InfrastructureRow({ item, onOpen }: { item: Infrastructure; onOpen: () => void }) {
  const { text, settled } = standing(item)
  return (
    <button type="button" onClick={onOpen} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
      <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON[item.spec.kind]}</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{item.spec.name}</span>
        <span className={cx('block truncate text-sm', settled ? 'text-emerald-700' : 'text-slate-500')}>{text}</span>
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
