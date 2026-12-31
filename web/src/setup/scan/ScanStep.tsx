// First boot's Your network step (#175, settled in the #161 prototype): the network map, where the
// switches and access points are trusted outward from the router, one hop at a time. Its id stays
// `scan`, from when it was a scan (#168), so no stored setup state needs moving.
//
// There is no scan: whatever the router hears shows up by itself, and the router asks each new one
// over SNMP what it is, so the switches and access points appear on the map, live, as they are heard,
// placed by what they and their neighbours tell. The map is the Network tab's (NetworkMap, with its
// marks from mark.ts), and draws what that one draws at first (#321): the router, the Internet, every
// switch and access point, and every device online, with the inferred switches they reveal; there is
// no funnel to change it, and no anomaly is drawn. A device has its group's mark, orange while it is
// still on an old IP (#321), and a tap opens its sheet as the Devices step has it (DeviceSheet,
// `firstBoot`): its name, and its group. A switch or an access point reached by cable is trusted from
// the moment it is found (#203): its colour at once, and a tap opens its sheet (InfrastructureSheet),
// which offers Adopt, or Set up by hand. One reached over Wi-Fi, an extender, is
// greyed with only its name until the owner trusts it, and so is everything behind it, which waits for
// it; once trusted it gets its colour back, and a green tick. Its sheet offers Trust first, and while
// it waits behind one nobody trusted yet, Trust says which ("Trust Cellar AP first"). The step's only
// button is Next.
import { useMemo } from 'react'
import { useLive, useReachable } from '../../api/live'
import { DeviceSheet } from '../../devices/DeviceSheet'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import type { Reach } from '../../pages/network/art'
import { useMark } from '../../pages/network/mark'
import { NetworkMap } from '../../pages/network/NetworkMap'
import { ONLINE_ONLY, ROUTER, tree, type Node } from '../../pages/network/tree'
import { useOpenSheet } from '../../ui/sheets'
import { reached as internetThere } from '../../wan/internet'
import { InternetSheet } from '../../wan/InternetSheet'
import { PhoneSheet } from '../../wan/PhoneSheet'
import { StepActions, type StepProps } from '../step'

export function ScanStep({ next }: StepProps) {
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const devices = useLive('devices')
  const reached = useReachable()
  const openSheet = useOpenSheet()
  const mark = useMark()

  const root = useMemo(() => infrastructure && links && devices && tree(infrastructure, links, devices, ONLINE_ONLY, [], wan), [infrastructure, links, devices, wan])

  const reach = (node: Node): Reach => (!reached ? 'unknown' : node.id === ROUTER || node.online ? 'reachable' : 'unreachable')
  const there = reached && wan ? internetThere(wan) : undefined
  const internet: Reach = there === undefined ? 'unknown' : there ? 'reachable' : 'unreachable'
  const onOpen = (node: Node) => {
    if (node.kind === 'internet') openSheet((sheet) => <InternetSheet {...sheet} />)
    else if (node.kind === 'phone') openSheet((sheet) => <PhoneSheet id={node.id} {...sheet} />)
    else if (node.kind === 'device') openSheet((sheet) => <DeviceSheet id={node.id} firstBoot {...sheet} />)
    else if (node.id !== ROUTER) openSheet((sheet) => <InfrastructureSheet id={node.id} {...sheet} />)
  }

  return (
    <>
      {/* From edge to edge of the screen, filling what the heading and the action bar leave. */}
      <div className="relative -mx-5 min-h-64 flex-1">{root && <NetworkMap root={root} reach={reach} internet={internet} mark={mark} onOpen={onOpen} tapOpens ticks />}</div>
      <StepActions actions={[{ label: 'Next', primary: true, leaves: true, onClick: next }]} />
    </>
  )
}
