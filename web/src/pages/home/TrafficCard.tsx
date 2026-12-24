// The Home tab's card for the traffic to and from the internet: what the home downloads and uploads
// now (#386). It opens the traffic sheet, with the live chart and the usage.
import { HOME } from '../../traffic/sources'
import { useSpeedNow } from '../../traffic/now'
import { TrafficSheet } from '../../traffic/TrafficSheet'
import { useOpenSheet } from '../../ui/sheets'
import { Card } from './Card'

export function TrafficCard() {
  const openSheet = useOpenSheet()
  const now = useSpeedNow(HOME)
  return (
    <Card className="mt-3" onClick={() => openSheet((sheet) => <TrafficSheet of={HOME} {...sheet} />)}>
      <span className="text-4xl" aria-hidden="true">📈</span>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">Traffic</span>
        <span className="block truncate text-sm text-slate-500 tabular-nums">{now ?? '\u00a0'}</span>
      </span>
    </Card>
  )
}
