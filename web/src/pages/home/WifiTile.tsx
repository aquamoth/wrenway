// The Home tab's tile for the household's Wi-Fi (#157): joining it is what anyone wants most from the
// router. It opens the Wi-Fi's sheet (WifiSheet), with the QR code, the name and the password. There
// is no tile until there is Wi-Fi.
import { useLive } from '../../api/live'
import { useOpenSheet } from '../../ui/sheets'
import { WifiSheet } from '../../wifi/WifiSheet'
import { Tile } from './Card'

export function WifiTile() {
  const wifi = useLive('wifi')?.[0]
  const openSheet = useOpenSheet()
  if (!wifi) return null
  return <Tile icon="📶" label="Wi-Fi" onClick={() => openSheet((sheet) => <WifiSheet {...sheet} />)} />
}
