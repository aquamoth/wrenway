// The Network tab, grown from the list view of variant A of prototype/daily-phone-ui: what the
// household's network depends on, each row with a dot that says whether it is reachable, live, and
// the household Wi-Fi to share (WifiCard), once there is one.
//
// The rows are the internet (the WAN: reachable while its lease reaches the internet), the router
// (the appliance itself: reachable while this page reaches it), and every switch and access point the
// owner trusted (reachable while the appliance sees it on the network). One in the Black hole is off
// the network on purpose, so it isn't listed. While this page can't reach the appliance, nothing else
// can be known, so the other dots turn grey.
//
// In this build switches and access points show only as reachable: the speed test and the links
// between them wait for adoption, and nothing opens from a row.
import { useId } from 'react'
import type { Infrastructure, Wan } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { ICON } from '../../infrastructure/InfrastructureRow'
import { ReachableRow, type Reach } from './ReachableRow'
import { WifiCard } from './WifiCard'

export function NetworkTab() {
  const heading = useId()
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const wifi = useLive('wifi')?.[0]
  const reached = useReachable()
  const known = (reach: Reach): Reach => (reached ? reach : 'unknown')
  const units = (infrastructure ?? []).filter(listed)

  return (
    <div>
      <h1 id={heading} className="mt-6 mb-3 text-2xl font-bold">Network</h1>
      {/* Nothing until the appliance has said. */}
      {wan && infrastructure && (
        <ul aria-labelledby={heading} className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
          <ReachableRow icon="🌐" name="Internet" reach={known(internet(wan))} />
          <ReachableRow icon="📦" name="Router" reach={reached ? 'reachable' : 'unreachable'} />
          {units.map((unit) => (
            <ReachableRow key={unit.id} icon={ICON[unit.spec.kind]} name={unit.spec.name} reach={known(unit.status.online ? 'reachable' : 'unreachable')} />
          ))}
        </ul>
      )}
      {wifi && <WifiCard wifi={wifi} />}
    </div>
  )
}

/** A switch or an access point the tab lists: one the owner trusted, unless it is in the Black hole. */
const listed = (unit: Infrastructure) => unit.spec.trusted && unit.spec.group !== 'black_hole'

/** Whether the internet is reachable: the WAN has a lease, and the internet comes through it. */
function internet(wan: Wan): Reach {
  if (wan.status.checking) return 'unknown'
  return wan.status.lease && wan.status.internet ? 'reachable' : 'unreachable'
}
