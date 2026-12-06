// Trust goes outward from the router, one hop at a time (#170, #175): a switch or an access point
// behind one nobody trusted yet waits for it, and its Trust button says so ("Trust Office switch
// first"). Its way up is the links the router worked out, each from the end nearer the router.
//
// And a word or two for why a check failed, on Check settings itself (`checkFailed`, #194).
import type { Infrastructure, Schemas } from '../api/client'
import { isSetUpByHand } from './InfrastructureRow'

/** The switch or access point nobody trusted yet nearest the router on `item`'s way up, if any. */
export function waitsFor(item: Infrastructure, infrastructure: Infrastructure[], links: Schemas['Link'][]): Infrastructure | undefined {
  let blocker: Infrastructure | undefined
  const passed = new Set([item.id])
  for (let id = item.id; ; ) {
    const up = links.find((l) => l.status.ends[1]?.item === id)?.status.ends[0]?.item
    if (!up || passed.has(up)) return blocker
    passed.add(up)
    const above = infrastructure.find((i) => i.id === up)
    if (above && isSetUpByHand(above) && !above.spec.trusted) blocker = above
    id = up
  }
}
/** A word or two on the failed check's button for why it failed (#194); the full why goes to the notification bar. */
export function checkFailed(item: Infrastructure): string {
  switch (item.status.check_failure?.reason) {
    case 'something_else':
      return 'another device'
    case 'public':
      return 'public on'
    case 'writes':
      return 'can write'
    default:
      return 'no answer'
  }
}
