// One switch or access point, in a list: its kind's icon, its name, and its make and model under it.
// Nothing opens from it yet: its bottom sheet, with the hand setup, comes with Trust.
import type { Infrastructure } from '../api/client'

const ICON = { switch: '🔀', access_point: '📡' } satisfies Record<Infrastructure['spec']['kind'], string>

export function InfrastructureRow({ item }: { item: Infrastructure }) {
  return (
    <div className="flex min-h-14 items-center gap-3 py-2">
      <span className="w-8 text-center text-2xl" aria-hidden="true">{ICON[item.spec.kind]}</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate font-medium">{item.spec.name}</span>
        {item.status.model && <span className="block truncate text-sm text-slate-500">{item.status.model}</span>}
      </span>
    </div>
  )
}
