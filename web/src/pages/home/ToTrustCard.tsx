// The Home tab's card for the switches and access points that wait for the owner's trust (#487), by
// name, while there are any: amber, as the untrusted devices' is. It opens the sheet of the one to
// trust first, with Trust at its foot.
import { useLive } from '../../api/live'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import { toTrust, toTrustTitle } from '../../infrastructure/toTrust'
import { useOpenSheet } from '../../ui/sheets'
import { HubDisc } from '../network/art'
import { itemNode } from '../network/tree'
import { Card } from './Card'

export function ToTrustCard() {
  const openSheet = useOpenSheet()
  const waiting = toTrust(useLive('infrastructure') ?? [])
  const first = waiting[0]
  if (!first) return null
  return (
    <Card className="mt-3" attention onClick={() => openSheet((sheet) => <InfrastructureSheet id={first.id} {...sheet} />)}>
      <span aria-hidden="true">
        <HubDisc node={itemNode(first)} label="" size={40} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">{toTrustTitle(waiting)}</span>
        <span className="block truncate text-sm text-slate-600">{waiting.map((i) => i.spec.name).join(', ')}</span>
      </span>
    </Card>
  )
}
