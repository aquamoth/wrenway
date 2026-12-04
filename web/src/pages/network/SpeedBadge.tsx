// A slow cable's speed, on its wire (#140, #152): an orange pill (needing attention, as the cable is)
// with the speed it runs at, short ("100M"), where the layout puts it (SPEED, layout.ts): on a
// device's wire just above its icon, or on a switch's elbow. It is no control of its own: the item at
// the cable's end opens the sheet that says why. It goes once the cable runs as fast as both ends can.
import { SPEED } from './layout'
import type { Point } from './shapes'
import { speedSaid, speedText } from './speed'

export function SpeedBadge({ at, mbps }: { at: Point; mbps: number }) {
  return (
    <span
      role="img"
      aria-label={`Runs at ${speedSaid(mbps)}, slower than both ends can`}
      className="pointer-events-none absolute flex items-center justify-center rounded-full border border-orange-500 bg-orange-50 text-[10px] font-semibold text-orange-800 tabular-nums"
      style={{ left: at.x - SPEED.w / 2, top: at.y - SPEED.h / 2, width: SPEED.w, height: SPEED.h }}
    >
      {speedText(mbps)}
    </span>
  )
}
