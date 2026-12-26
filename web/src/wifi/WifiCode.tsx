// The household's Wi-Fi as a QR code a phone's camera joins with (./wifiCode.ts), wherever it shows: on
// the Wi-Fi's sheet, and while an access group's door is open (../groups/AddDeviceSheet.tsx).
import { useMemo } from 'react'
import { qrCode, wifiText } from './wifiCode'

export function WifiCode({ name, password }: { name: string; password: string }) {
  const code = useMemo(() => qrCode(wifiText(name, password)), [name, password])
  return (
    <svg role="img" aria-label={`QR code to join ${name}`} viewBox={`-2 -2 ${code.size + 4} ${code.size + 4}`} shapeRendering="crispEdges" className="mx-auto size-52">
      <path d={code.path} className="fill-slate-900" />
    </svg>
  )
}
