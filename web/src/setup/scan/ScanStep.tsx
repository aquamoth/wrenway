// First boot's Your network step (#175, settled in the #161 prototype): the network map, where the
// switches and access points are trusted outward from the router, one hop at a time. Its id stays
// `scan`, from when it was a scan (#168), so no stored setup state needs moving.
//
// There is no scan: whatever the router hears shows up by itself, and the router asks each new one
// over SNMP what it is, so the switches and access points appear on the map, live, as they are heard,
// placed by what they and their neighbours tell. The map draws the router, the Internet, and every
// switch and access point; no device, and so no inferred switch. One reached by cable is trusted from
// the moment it is found (#203): its colour at once, and a tap opens its sheet (InfrastructureSheet)
// with the hand-setup steps, Open settings and Check settings. One reached over Wi-Fi, an extender, is
// greyed with only its name until the owner trusts it, and so is everything behind it, which waits for
// it; once trusted it gets its colour back, and a green tick. Its sheet offers Trust first, and while
// it waits behind one nobody trusted yet, Trust says which ("Trust Cellar AP first"). The step's only
// button is Next.
import { useMemo } from 'react'
import { useLive, useReachable } from '../../api/live'
import { isShown } from '../../devices/shown'
import { useGroups } from '../../groups/live'
import { lookOf } from '../../groups/look'
import { isSetUpByHand } from '../../infrastructure/InfrastructureRow'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import type { Reach } from '../../pages/network/art'
import { NetworkMap } from '../../pages/network/NetworkMap'
import { EVERY_DEVICE, ROUTER, tree, type Node } from '../../pages/network/tree'
import { useOpenSheet } from '../../ui/sheets'
import { StepActions, type StepProps } from '../step'

export function ScanStep({ next }: StepProps) {
  const wan = useLive('wans')?.[0]
  const infrastructure = useLive('infrastructure')
  const links = useLive('links')
  const groups = useGroups()
  const reached = useReachable()
  const openSheet = useOpenSheet()

  // The router and the switches and access points: no device, no inferred switch.
  const root = useMemo(() => infrastructure && links && tree(infrastructure.filter((i) => i.id === ROUTER || (isSetUpByHand(i) && isShown(i))), links, [], EVERY_DEVICE), [infrastructure, links])

  const reach = (node: Node): Reach => (!reached ? 'unknown' : node.id === ROUTER || node.online ? 'reachable' : 'unreachable')
  const internet: Reach = !reached || !wan || wan.status.checking ? 'unknown' : wan.status.lease && wan.status.internet ? 'reachable' : 'unreachable'
  // Only one in the Black hole has a mark: one that waits for trust is greyed instead.
  const mark = (node: Node) => (node.apart ? `${lookOf(node.apart).icon} ${groups?.find((g) => g.id === node.apart)?.spec.name ?? node.apart}` : undefined)
  const onOpen = (node: Node) => {
    if (node.id !== ROUTER) openSheet((sheet) => <InfrastructureSheet id={node.id} {...sheet} />)
  }

  return (
    <>
      {/* From edge to edge of the screen, filling what the heading and the action bar leave. */}
      <div className="relative -mx-5 min-h-64 flex-1">{root && <NetworkMap root={root} reach={reach} internet={internet} mark={mark} onOpen={onOpen} tapOpens ticks />}</div>
      <StepActions actions={[{ label: 'Next', primary: true, leaves: true, onClick: next }]} />
    </>
  )
}
