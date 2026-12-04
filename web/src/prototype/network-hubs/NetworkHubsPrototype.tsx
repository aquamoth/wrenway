// PROTOTYPE (#161), throwaway: the network map as a star of hubs, on mock data with no appliance
// behind it. Two screens, flipped by the prototype's own switcher: the Network tab's map, and first
// boot's Scan step on the same map. `pnpm prototype:hubs` opens it.
import { useState } from 'react'
import { PrototypeSwitcher } from '../PrototypeSwitcher'
import { MapScreen } from './MapScreen'
import { ScanScreen } from './ScanScreen'

const SCREENS = [
  { key: 'map', name: 'Map' },
  { key: 'scan', name: 'Scan' },
]

export function NetworkHubsPrototype() {
  const [screen, setScreen] = useState(() => new URLSearchParams(location.search).get('screen') ?? 'map')
  const change = (key: string) => {
    const url = new URL(location.href)
    url.searchParams.set('screen', key)
    history.replaceState(null, '', url)
    setScreen(key)
  }
  return (
    <>
      {screen === 'scan' ? <ScanScreen /> : <MapScreen />}
      <PrototypeSwitcher screens={SCREENS} current={screen} onChange={change} at={screen === 'scan' ? { left: '0.5rem', bottom: '5.6rem' } : { left: '50%', bottom: '1rem', transform: 'translateX(-50%)' }} />
    </>
  )
}
