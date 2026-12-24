// How much the whole home, a device or an access group downloads and uploads now, by the latest live
// reading (#386): for a card or a row that opens the traffic sheet.
import { useLive } from '../api/live'
import { speedIn, useTrafficUnit } from '../ui/trafficUnit'
import type { UsageOf } from './sources'

/** In words: "Download 104 · Upload 0.2 Mbit/s"; `undefined` until the router has told. */
export function useSpeedNow(of: UsageOf): string | undefined {
  const reading = useLive('traffic')?.[0]
  const unit = useTrafficUnit()
  if (!reading) return undefined
  const mine = of.kind === 'home' ? reading.groups : of.kind === 'device' ? reading.devices.filter((d) => d.device === of.id) : reading.groups.filter((g) => g.group === of.id)
  const speed = (bytes: (m: (typeof mine)[number]) => number) => speedIn((mine.reduce((sum, m) => sum + bytes(m), 0) * 8) / reading.seconds, unit)
  return `Download ${speed((m) => m.received_bytes)} · Upload ${speed((m) => m.sent_bytes)} ${unit}`
}
