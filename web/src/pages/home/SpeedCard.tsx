// The Home tab's card for the speed tests: what the last one of the internet measured (#417). It opens
// their sheet.
import { useLive } from '../../api/live'
import { INTERNET, shortLine } from '../../speed/line'
import { SPEED_ICON, SpeedSheet } from '../../speed/SpeedSheet'
import { useOpenSheet } from '../../ui/sheets'
import { useTrafficUnit } from '../../ui/trafficUnit'
import { Card } from './Card'

export function SpeedCard() {
  const openSheet = useOpenSheet()
  const unit = useTrafficUnit()
  const internet = useLive('speed_tests')?.find((t) => t.id === INTERNET)
  return (
    <Card className="mt-3" onClick={() => openSheet((sheet) => <SpeedSheet {...sheet} />)}>
      <span className="text-4xl" aria-hidden="true">{SPEED_ICON}</span>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">Speed</span>
        <span className="block truncate text-sm text-slate-500 tabular-nums">{internet ? shortLine(internet.status, unit).text : ' '}</span>
      </span>
    </Card>
  )
}
