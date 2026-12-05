// PROTOTYPE (#161), throwaway: the network map as a star of hubs, on mock data with no appliance
// behind it. The prototype's own switcher flips two choices, each kept in the address: the screen
// (`?screen=map|first-boot`: the Network tab's map, or first boot's view of the same map, filling in
// by itself) and the variant (`?variant=ports|interfaces`: lines from each port square on a panel,
// or from interface circles on a round hub's rim). `pnpm prototype:hubs` opens it.
import { useState } from 'react'
import { PrototypeSwitcher } from '../PrototypeSwitcher'
import type { Variant } from './layout'
import { MapScreen } from './MapScreen'
import { FirstBootScreen } from './FirstBootScreen'

const SCREENS = [
  { key: 'map', name: 'Map' },
  { key: 'first-boot', name: 'First boot' },
]

const VARIANTS = [
  { key: 'ports', name: 'Ports' },
  { key: 'interfaces', name: 'Interfaces' },
]

const param = (name: string) => new URLSearchParams(location.search).get(name)

export function NetworkHubsPrototype() {
  const [screen, setScreen] = useState(() => param('screen') ?? 'map')
  const [variant, setVariant] = useState<Variant>(() => (param('variant') === 'interfaces' ? 'interfaces' : 'ports'))
  const keep = (name: string, value: string) => {
    const url = new URL(location.href)
    url.searchParams.set(name, value)
    history.replaceState(null, '', url)
  }
  const firstBoot = screen === 'first-boot'
  return (
    <>
      {firstBoot ? <FirstBootScreen variant={variant} /> : <MapScreen variant={variant} />}
      <PrototypeSwitcher
        groups={[
          { label: 'Screen', options: SCREENS, current: screen, onChange: (key) => (keep('screen', key), setScreen(key)) },
          { label: 'Variant', options: VARIANTS, current: variant, onChange: (key) => (keep('variant', key), setVariant(key as Variant)) },
        ]}
        // On first boot, just above Next.
        at={{ left: '50%', bottom: firstBoot ? '6rem' : '1rem', transform: 'translateX(-50%)' }}
      />
    </>
  )
}
