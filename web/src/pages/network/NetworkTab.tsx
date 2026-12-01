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
// The Router's row opens its sheet (system/RouterSheet.tsx): Restart, and the factory reset in its
// danger zone. In this build switches and access points show only as reachable: the speed test and
// the links between them wait for adoption, and nothing opens from their rows.
import { useId } from 'react'
import type { Infrastructure, Wan } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { useOpenSheet } from '../../daily/sheets'
import { ICON } from '../../infrastructure/InfrastructureRow'
import { ROUTER_ICON, RouterSheet } from '../../system/RouterSheet'
import { ReachableRow, type Reach } from './ReachableRow'
import { WifiCard } from './WifiCard'

export function NetworkTab() {
  const heading = useId()
  const openSheet = useOpenSheet()
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const wifi = useLive('wifi')?.[0]
  const reached = useReachable()
  const known = (reach: Reach): Reach => (reached ? reach : 'unknown')
  const listed = (infrastructure ?? []).filter(isListed)

  return (
    <div>
      <h1 id={heading} className="mt-6 mb-3 text-2xl font-bold">Network</h1>
      {/* Nothing until the appliance has said. */}
      {wan && infrastructure && (
        <ul aria-labelledby={heading} className="divide-y divide-slate-100 rounded-2xl bg-white px-3 py-1 shadow-sm">
          <ReachableRow icon="🌐" name="Internet" reach={known(internet(wan))} />
          <ReachableRow icon={ROUTER_ICON} name="Router" reach={reach(reached)} onOpen={() => openSheet((sheet) => <RouterSheet {...sheet} />)} />
          {listed.map((item) => (
            <ReachableRow key={item.id} icon={ICON[item.spec.kind]} name={item.spec.name} reach={known(reach(item.status.online))} />
          ))}
        </ul>
      )}
      {wifi && <WifiCard wifi={wifi} />}
    </div>
  )
}

/** A switch or an access point the tab lists: one the owner trusted, unless it is in the Black hole. */
const isListed = (item: Infrastructure) => item.spec.trusted && item.spec.group !== 'black_hole'

/** Whether the internet is reachable: the WAN has a lease, and the internet comes through it. */
function internet(wan: Wan): Reach {
  if (wan.status.checking) return 'unknown'
  return reach(!!wan.status.lease && wan.status.internet)
}

const reach = (reachable: boolean): Reach => (reachable ? 'reachable' : 'unreachable')
