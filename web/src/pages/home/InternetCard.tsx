// The Home tab's card for the internet, amber, while the internet port has none (#507): what the home
// uses until it is back, or what to do. It opens the Internet's sheet.
import { useLive } from '../../api/live'
import { useOpenSheet } from '../../ui/sheets'
import { down, trouble } from '../../wan/internet'
import { InternetSheet } from '../../wan/InternetSheet'
import { Card } from './Card'

export function InternetCard() {
  const openSheet = useOpenSheet()
  const wan = useLive('wans')?.[0]
  if (!wan || !down(wan)) return null
  return (
    <Card className="mt-6" attention onClick={() => openSheet((sheet) => <InternetSheet daily {...sheet} />)}>
      <span className="text-4xl" aria-hidden="true">🌐</span>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold">The internet is down</span>
        <span className="block text-sm text-slate-600">{trouble(wan)}</span>
      </span>
    </Card>
  )
}
