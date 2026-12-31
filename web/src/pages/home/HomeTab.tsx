// The Home tab, grown from variant A of prototype/daily-phone-ui: the internet port first, while the
// router doesn't know it (InternetPortCard.tsx), or the internet, while it is down (InternetCard.tsx, #507), the router's own version, while there is something to
// say or do (FirmwareCards.tsx), a card for the devices, one for the switches and access points to
// trust (#487) and one for the devices in Untrusted, each while there are any, one for the traffic
// (#386), one for the speed tests (#417), and tiles for daily jobs, all live, the devices those the
// web UI shows (devices/shown.ts): the Wi-Fi (once
// there is one), Family and History, side by side in one row. Each card is a file of its own, listed
// here in the order the tab shows them; a card or tile for something new goes in the same way.
import type { TabProps } from '../../daily/tab'
import { Tile } from './Card'
import { useShownDevices } from '../../devices/shown'
import { DevicesCard } from './DevicesCard'
import { FirmwareCards } from './FirmwareCards'
import { HistoryTile } from './HistoryTile'
import { InternetCard } from './InternetCard'
import { InternetPortCard } from './InternetPortCard'
import { SpeedCard } from './SpeedCard'
import { ToTrustCard } from './ToTrustCard'
import { TrafficCard } from './TrafficCard'
import { UntrustedCard } from './UntrustedCard'
import { WifiTile } from './WifiTile'

export function HomeTab({ go }: TabProps) {
  const devices = useShownDevices()
  return (
    <div>
      <h1 className="mt-10 text-center text-3xl font-bold">Home</h1>
      <InternetPortCard />
      <InternetCard />
      <FirmwareCards />
      {devices && <DevicesCard devices={devices} go={go} />}
      <ToTrustCard />
      {devices && <UntrustedCard devices={devices} />}
      <TrafficCard />
      <SpeedCard />
      <div className="mt-6 grid auto-cols-fr grid-flow-col gap-3">
        <WifiTile />
        <Tile icon="👪" label="Family" onClick={() => go('family')} />
        <HistoryTile />
      </div>
    </div>
  )
}
