// The Network tab: the network map (#169), a star of hubs with a fisheye focus, live, filling the
// screen under the heading, from edge to edge of the window. The household's Wi-Fi is on the Home tab
// (WifiTile). There is no scan (#168): a switch or an access point plugged in shows up by itself once
// the router hears it.
//
// The map (NetworkMap.tsx) is drawn from the tree of what hangs off what (tree.ts). The funnel right
// of the heading opens the filters (Filters.tsx), which pick which known devices it draws, online ones
// only at first; what the web UI hides (devices/shown.ts) it never draws. Where the network doesn't
// carry out the router's plan, an anomaly the owner hasn't accepted draws what it is on orange: a
// hub's outline, an interface, the line leaving it.
//
// The Internet, the router and each switch and access point have a dot before their names that says
// whether they are reachable, live (the Internet while the WAN's lease reaches it, the router while
// this page reaches it, the rest while the appliance sees them). While this page can't reach the
// appliance nothing else can be known, so the other dots turn grey.
import { useMemo } from 'react'
import type { Wan } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { DeviceSheet } from '../../devices/DeviceSheet'
import type { TabProps } from '../../daily/tab'
import { useGroups } from '../../groups/live'
import { lookOf } from '../../groups/look'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import { useOpenSheet } from '../../ui/sheets'
import type { Reach } from './art'
import { useFilter } from './filter'
import { Funnel } from './Filters'
import { NetworkMap } from './NetworkMap'
import { ROUTER, tree, type Node } from './tree'

export function NetworkTab({ go }: TabProps) {
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const anomalies = useLive('anomalies')
  const devices = useLive('devices')
  const groups = useGroups()
  const reached = useReachable()
  const openSheet = useOpenSheet()
  const filter = useFilter()

  const root = useMemo(() => infrastructure && links && devices && tree(infrastructure, links, devices, filter, anomalies), [infrastructure, links, devices, filter, anomalies])

  const known = (reach: Reach): Reach => (reached ? reach : 'unknown')
  const reach = (node: Node): Reach => (node.id === ROUTER ? state(reached) : known(state(node.online)))
  const mark = (node: Node) => {
    const id = node.kind === 'device' ? node.group : node.apart
    if (!id) return undefined
    return `${lookOf(id).icon} ${groups?.find((g) => g.id === id)?.spec.name ?? id}`
  }
  const onOpen = (node: Node) =>
    openSheet((sheet) =>
      node.kind === 'device' ? <DeviceSheet id={node.id} {...sheet} /> : <InfrastructureSheet id={node.id} onSettings={node.id === ROUTER ? () => go('settings') : undefined} {...sheet} />,
    )

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="mt-6 mb-3 flex items-center justify-between gap-2">
        <h1 className="text-2xl font-bold">Network</h1>
        <Funnel />
      </div>
      {/* From edge to edge of the window, whatever the column's width. */}
      <div className="relative min-h-64 flex-1" style={{ marginInline: 'calc(50% - 50vw)' }}>
        {/* Nothing until the appliance has said. */}
        {wan && root && <NetworkMap root={root} reach={reach} internet={known(internet(wan))} mark={mark} onOpen={onOpen} />}
      </div>
    </div>
  )
}

/** Whether the internet is reachable: the WAN has a lease, and the internet comes through it. */
function internet(wan: Wan): Reach {
  if (wan.status.checking) return 'unknown'
  return state(!!wan.status.lease && wan.status.internet)
}

const state = (reachable: boolean): Reach => (reachable ? 'reachable' : 'unreachable')
