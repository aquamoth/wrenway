// The Network tab: the network map (#169), a star of hubs with a fisheye focus, live, filling the
// screen under the heading, from edge to edge of the window. Wi-Fi settings opens the same sheet as the Home
// tile. There is no scan (#168): a switch or an access point plugged in shows up by itself once
// the router hears it.
//
// A sheet opened from the map can follow to another item (infrastructure/follow.ts): a Wi-Fi client
// in its access point's list, the item at the other end of its cable (a hub's port panel, a
// "Connected to" row). The map's focus moves there and the sheet switches to that item's, a hub's
// opening on the port the cable arrives on (#172).
//
// The map (NetworkMap.tsx) is drawn from the tree of what hangs off what (tree.ts). The funnel right
// of the heading opens the filters (Filters.tsx), which pick which known devices it draws, online ones
// only at first; what the web UI hides (devices/shown.ts) it never draws. Where the network doesn't
// carry out the router's plan, an anomaly the owner hasn't accepted draws what it is on orange: a
// hub's outline, an interface, the line leaving it. A device on its way to its group's subnet (#197)
// says so after its group in its mark: "moving, by 12:02", or "not moved" once it is past then
// (devices/moving.ts).
//
// The Internet, the router and each switch and access point have a dot before their names that says
// whether they are reachable, live (the Internet while the WAN's lease reaches it, the router while
// this page reaches it, the rest while the appliance sees them). While this page can't reach the
// appliance nothing else can be known, so the other dots turn grey.
import { useMemo, useState } from 'react'
import type { Wan } from '../../api/client'
import { useLive, useReachable } from '../../api/live'
import { DeviceSheet } from '../../devices/DeviceSheet'
import type { TabProps } from '../../daily/tab'
import { useGroups } from '../../groups/live'
import { movingMark } from '../../devices/moving'
import type { Target } from '../../infrastructure/follow'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import { useOpenSheet, type SheetProps } from '../../ui/sheets'
import { WifiSheet } from '../../wifi/WifiSheet'
import type { Reach } from './art'
import { useFilter } from './filter'
import { Funnel } from './Filters'
import { NetworkMap } from './NetworkMap'
import { keyOf, ROUTER, tree, type Node } from './tree'

export function NetworkTab({ go }: TabProps) {
  const wan = useLive('wans')?.[0]
  const wifi = useLive('wifi')?.[0]
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const anomalies = useLive('anomalies')
  const devices = useLive('devices')
  const groups = useGroups()
  const reached = useReachable()
  const openSheet = useOpenSheet()
  const filter = useFilter()
  const [focus, setFocus] = useState<{ key: string }>()

  const root = useMemo(() => infrastructure && links && devices && tree(infrastructure, links, devices, filter, anomalies), [infrastructure, links, devices, filter, anomalies])

  const known = (reach: Reach): Reach => (reached ? reach : 'unknown')
  const reach = (node: Node): Reach => (node.id === ROUTER ? state(reached) : known(state(node.online)))
  const mark = (node: Node) => {
    const id = node.kind === 'device' ? node.group : node.apart
    if (!id) return undefined
    const name = groups?.find((g) => g.id === id)?.spec.name ?? id
    return { group: id, text: node.moving ? `${name} · ${movingMark(node.moving)}` : name }
  }
  /** The sheet of a device or an item of infrastructure, which follows from itself to another item. */
  const draw = ({ kind, id, port }: Target, sheet: SheetProps) => {
    const follow = (to: Target) => {
      sheet.onClose()
      setFocus({ key: keyOf(to.kind, to.id) })
      openSheet((next) => draw(to, next))
    }
    return kind === 'device' ? <DeviceSheet id={id} follow={follow} {...sheet} /> : <InfrastructureSheet id={id} port={port} onSettings={id === ROUTER ? () => go('settings') : undefined} follow={follow} {...sheet} />
  }
  const onOpen = (node: Node) => openSheet((sheet) => draw({ kind: node.kind === 'device' ? 'device' : 'item', id: node.id }, sheet))

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="mt-6 mb-3 flex items-center justify-between gap-2">
        <h1 className="text-2xl font-bold">Network</h1>
        {wifi && (
          <button type="button" className="ml-auto min-h-11 rounded-xl px-2 text-sm font-semibold text-blue-600 active:bg-blue-50" onClick={() => openSheet((sheet) => <WifiSheet {...sheet} />)}>
            Wi-Fi settings
          </button>
        )}
        <Funnel />
      </div>
      {/* From edge to edge of the window, whatever the column's width. */}
      <div className="relative min-h-64 flex-1" style={{ marginInline: 'calc(50% - 50vw)' }}>
        {/* Nothing until the appliance has said. */}
        {wan && root && <NetworkMap root={root} reach={reach} internet={known(internet(wan))} mark={mark} onOpen={onOpen} focus={focus} />}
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
