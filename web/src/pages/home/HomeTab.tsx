// The Home tab, grown from variant A of prototype/daily-phone-ui: a card for the devices, a card for
// the devices in Untrusted while there are any, and tiles for daily jobs, all live. Each card is a
// file of its own, listed here in the order the tab shows them; a card or tile for something new
// goes in the same way.
import { useLive } from '../../api/live'
import type { TabProps } from '../../daily/tab'
import { Tile } from './Card'
import { DevicesCard } from './DevicesCard'
import { HistoryTile } from './HistoryTile'
import { UntrustedCard } from './UntrustedCard'

export function HomeTab({ go }: TabProps) {
  const devices = useLive('devices')
  return (
    <div>
      <h1 className="mt-10 text-center text-3xl font-bold">Home</h1>
      {devices && <DevicesCard devices={devices} go={go} />}
      {devices && <UntrustedCard devices={devices} />}
      <div className="mt-6 grid grid-cols-2 gap-3">
        <Tile icon="👪" label="Family Wi-Fi" onClick={() => go('family')} />
        <HistoryTile />
      </div>
    </div>
  )
}
