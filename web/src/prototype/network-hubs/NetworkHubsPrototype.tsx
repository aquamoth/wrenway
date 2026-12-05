// PROTOTYPE (#161), throwaway: the network map as a star of hubs, on mock data with no appliance
// behind it. The prototype's own switcher flips the screen, kept in the address
// (`?screen=map|first-boot`): the Network tab's map, or first boot's view of the same map, filling in
// by itself. `pnpm prototype:hubs` opens it.
import { useState } from 'react'
import { PrototypeSwitcher } from '../PrototypeSwitcher'
import { MapScreen } from './MapScreen'
import { FirstBootScreen } from './FirstBootScreen'

const SCREENS = [
  { key: 'map', name: 'Map' },
  { key: 'first-boot', name: 'First boot' },
]

export function NetworkHubsPrototype() {
  const [screen, setScreen] = useState(() => new URLSearchParams(location.search).get('screen') ?? 'map')
  const show = (key: string) => {
    const url = new URL(location.href)
    url.searchParams.set('screen', key)
    history.replaceState(null, '', url)
    setScreen(key)
  }
  const firstBoot = screen === 'first-boot'
  return (
    <>
      {firstBoot ? <FirstBootScreen /> : <MapScreen />}
      <PrototypeSwitcher
        groups={[{ label: 'Screen', options: SCREENS, current: screen, onChange: show }]}
        // On first boot, just above Next.
        at={{ left: '50%', bottom: firstBoot ? '6rem' : '1rem', transform: 'translateX(-50%)' }}
      />
    </>
  )
}
