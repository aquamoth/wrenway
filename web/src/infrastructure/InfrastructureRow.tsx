// The router, a switch or an access point in a list (docs/design/interaction.md): its disc as the map
// draws it, its name, a status line with whether it is there or what it waits for (`rowLine`), and a
// chevron. A tap opens its bottom sheet.
import type { Infrastructure } from '../api/client'
import { useLive } from '../api/live'
import { HubDisc } from '../pages/network/art'
import { itemNode } from '../pages/network/tree'
import { cx } from '../ui/cx'
import { rowLine, type SetupLine } from './stage'

/**
 * Whether an item of infrastructure is a switch or an access point the router found, which the owner sets
 * up by hand: not the router itself, nor an inferred switch, which the appliance works out.
 */
export const isSetUpByHand = (item: Infrastructure) => item.spec.kind === 'switch' || item.spec.kind === 'access_point'

const COLOUR = { plain: 'text-slate-500', good: 'text-emerald-700', busy: 'text-amber-700', bad: 'text-orange-700' } satisfies Record<SetupLine['tone'], string>

export function InfrastructureRow({ item, onOpen }: { item: Infrastructure; onOpen: () => void }) {
  const anomalies = useLive('anomalies') ?? []
  const { text, tone } = rowLine(item)
  return (
    <button type="button" onClick={onOpen} className="flex min-h-14 w-full items-center gap-3 py-2 text-left active:bg-slate-50">
      <span className="flex w-8 justify-center" aria-hidden="true">
        <HubDisc node={itemNode(item, anomalies)} label="" greyed={item.spec.trusted === false} size={36} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{item.spec.name}</span>
        <span className={cx('block truncate text-xs', COLOUR[tone])}>{text}</span>
      </span>
      <span className="text-xl text-slate-300" aria-hidden="true">›</span>
    </button>
  )
}
