// The router and the household's switches and access points, above the devices, so that the sheet of
// each is a tap away without finding it on the map: the router first, then the others in the order the
// appliance first saw them. Not an inferred switch, which is nobody's to open, nor one the web UI hides
// (devices/shown.ts).
import { useLive } from '../../api/live'
import type { TabProps } from '../../daily/tab'
import { isShown } from '../../devices/shown'
import { InfrastructureRow, isSetUpByHand } from '../../infrastructure/InfrastructureRow'
import { useOpenTarget } from '../../infrastructure/openTarget'

export function InfrastructureSection({ go }: TabProps) {
  const open = useOpenTarget(go)
  const all = useLive('infrastructure')
  if (!all) return null
  const items = [...all.filter((i) => i.spec.kind === 'appliance'), ...all.filter((i) => isSetUpByHand(i) && isShown(i))]
  return (
    <section aria-labelledby="infrastructure">
      <h2 id="infrastructure" className="mt-6 mb-3 text-2xl font-bold">Infrastructure</h2>
      <div className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
        {items.map((item) => <InfrastructureRow key={item.id} item={item} onOpen={() => open({ kind: 'item', id: item.id })} />)}
      </div>
    </section>
  )
}
