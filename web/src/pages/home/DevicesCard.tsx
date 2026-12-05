// The Home tab's card for the household's devices: how many there are, and how many are on the
// network now, of those the web UI shows (devices/shown.ts, handed in by the Home tab). A device in
// the Black hole is off the network for good, so it isn't counted, as on variant A of
// prototype/daily-phone-ui. It opens the Devices tab.
import type { Device } from '../../api/client'
import type { TabProps } from '../../daily/tab'
import { plural } from '../../ui/plural'
import { Card } from './Card'

export function DevicesCard({ devices, go }: { devices: Device[]; go: TabProps['go'] }) {
  const counted = devices.filter((d) => d.spec.group !== 'black_hole')
  const online = counted.filter((d) => d.status.online).length
  return (
    <Card className="mt-6" onClick={() => go('devices')}>
      <span className="text-4xl" aria-hidden="true">📱</span>
      <span className="flex-1">
        <span className="block font-semibold">{plural(counted.length, 'device')}</span>
        <span className="block text-sm text-slate-500">{online} online</span>
      </span>
    </Card>
  )
}
