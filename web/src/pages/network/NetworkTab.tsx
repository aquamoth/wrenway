// The Network tab: the wiring scheme of the box's ports and what is plugged into them, variant B of
// prototype/network-wiring (#140), live. The household's Wi-Fi is on the Home tab (WifiTile). Scan,
// right of the title, looks for switches and access points plugged in since (ScanButton, #164).
//
// The scheme (Scheme.tsx) draws one item large with its nearest neighbours: at first the router,
// with the Internet above its WAN port and what is on its LAN ports below. A tap on a neighbour
// moves the scheme to it, with what it hangs off above it and the way back to the router on top
// (Path.tsx); a tap on the item in focus opens its sheet, and a tap on a device the device's. A
// neighbour's own neighbours fold away (+N) and unfold in place. Filters above it (Filters.tsx) pick
// which known devices it draws; what the web UI hides (devices/shown.ts) it never draws. Where the network doesn't carry out the router's plan, an anomaly the
// owner hasn't accepted draws what it is on orange: an item, a port, the cable leaving that port.
//
// What today's list said stays: the Internet, the router and each switch and access point have a dot
// before their names that says whether they are reachable, live (the Internet while the WAN's lease
// reaches it, the router while this page reaches it, the rest while the appliance sees them). While
// this page can't reach the appliance nothing else can be known, so the other dots turn grey.
import { useMemo, useState } from 'react'
import type { Wan } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { DeviceSheet } from '../../devices/DeviceSheet'
import type { TabProps } from '../../daily/tab'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import { useOpenSheet } from '../../ui/sheets'
import { Filters } from './Filters'
import { Path } from './Path'
import type { Reach } from './ReachDot'
import { ScanButton } from './ScanButton'
import { Scheme } from './Scheme'
import { EVERY_DEVICE, index, pathTo, ROUTER, scheme, type Filter, type Node } from './scheme'

const ROUTER_KEY = `item:${ROUTER}`

export function NetworkTab({ go }: TabProps) {
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const anomalies = useLive('anomalies')
  const devices = useLive('devices')
  const reached = useReachable()
  const openSheet = useOpenSheet()
  const [filter, setFilter] = useState<Filter>(EVERY_DEVICE)
  const [focusKey, setFocus] = useState(ROUTER_KEY)
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set())

  const root = useMemo(() => infrastructure && links && devices && scheme(infrastructure, links, devices, filter, anomalies), [infrastructure, links, devices, filter, anomalies])
  const all = useMemo(() => root && index(root), [root])
  // An item that left the scheme (no longer trusted, say) takes the scheme back to the router.
  const focus = all?.get(focusKey) ?? all?.get(ROUTER_KEY)

  const known = (reach: Reach): Reach => (reached ? reach : 'unknown')
  const reach = (node: Node): Reach => (node.key === ROUTER_KEY ? state(reached) : known(state(node.online)))
  const fold = (node: Node) =>
    setOpen((open) => {
      const next = new Set(open)
      if (!next.delete(node.key)) next.add(node.key)
      return next
    })
  const openItem = (node: Node) => openSheet((sheet) => <InfrastructureSheet id={node.id} onSettings={node.key === ROUTER_KEY ? () => go('settings') : undefined} {...sheet} />)
  const openDevice = (node: Node) => openSheet((sheet) => <DeviceSheet id={node.id} {...sheet} />)

  return (
    <div>
      <div className="mt-6 mb-3 flex items-center justify-between gap-2">
        <h1 className="text-2xl font-bold">Network</h1>
        <ScanButton />
      </div>
      <Filters filter={filter} onChange={setFilter} />
      {/* Nothing until the appliance has said. */}
      {wan && all && focus && (
        <>
          <Path path={pathTo(all, focus.node.key)} onMove={(node) => setFocus(node.key)} />
          <Scheme
            focus={focus.node}
            up={focus.up}
            open={open}
            internet={known(internet(wan))}
            reach={reach}
            onItem={openItem}
            onMove={(node) => setFocus(node.key)}
            onDevice={openDevice}
            onFold={fold}
          />
        </>
      )}
    </div>
  )
}

/** Whether the internet is reachable: the WAN has a lease, and the internet comes through it. */
function internet(wan: Wan): Reach {
  if (wan.status.checking) return 'unknown'
  return state(!!wan.status.lease && wan.status.internet)
}

const state = (reachable: boolean): Reach => (reachable ? 'reachable' : 'unreachable')
