// The quiet mark under an item's name on the network map (`Mark` in scene.ts), the same on first
// boot's Your network step and on the Network tab: a device's access group, then that it moves to
// its group's subnet (#197, ../../devices/moving.ts) or, orange, that it is still on an old IP
// (#321, ../../devices/oldIp.ts); the group a switch or an access point is apart in; whether a phone on the router's USB is in use (#507). NetworkMap
// draws a hub's only while it is in the Black hole, or apart and not greyed.
import { movingMark } from '../../devices/moving'
import { OLD_IP_MARK } from '../../devices/oldIp'
import { useGroups } from '../../groups/live'
import type { Mark } from './scene'
import type { Node } from './tree'

/** The mark of each item, by the access groups' names, live. */
export function useMark(): (node: Node) => Mark | undefined {
  const groups = useGroups()
  return (node) => {
    if (node.kind === 'phone') return { text: node.state!, warn: node.attention }
    const id = node.kind === 'device' ? node.group : node.apart
    if (!id) return undefined
    const name = groups?.find((g) => g.id === id)?.spec.name ?? id
    if (node.oldIp) return { group: id, text: `${name} · ${OLD_IP_MARK}`, warn: true }
    return { group: id, text: node.moving ? `${name} · ${movingMark(node.moving)}` : name }
  }
}
