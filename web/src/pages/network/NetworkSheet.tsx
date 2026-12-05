// The sheet the network map opens (#172): a device's, or an item of infrastructure's, the router's with
// its row to the Settings tab. Following a cable from it (a name in a hub's port panel, or a device's
// "Connected to") switches it, in its place, to what is at the other end, a hub opening on the port the
// cable arrives on, and moves the map's focus there (`onFollow`). The new sheet is drawn up at once,
// with no slide (`SwitchedSheet`), and starts afresh: its own scroll, its panel on that port.
import { useState } from 'react'
import { DeviceSheet } from '../../devices/DeviceSheet'
import type { Target } from '../../infrastructure/follow'
import { InfrastructureSheet } from '../../infrastructure/InfrastructureSheet'
import { SwitchedSheet } from '../../ui/BottomSheet'
import type { SheetProps } from '../../ui/sheets'
import { ROUTER } from './tree'

export function NetworkSheet({ start, onFollow, onSettings, open, onClose }: SheetProps & { start: Target; onFollow: (to: Target) => void; onSettings: () => void }) {
  const [at, setAt] = useState({ to: start, switched: false })
  const follow = (to: Target) => {
    setAt({ to, switched: true })
    onFollow(to)
  }
  const { to } = at
  const sheet = { open, onClose, follow }
  return (
    <SwitchedSheet.Provider value={at.switched}>
      {to.kind === 'device' ? (
        <DeviceSheet key={`device:${to.id}`} id={to.id} {...sheet} />
      ) : (
        <InfrastructureSheet key={`item:${to.id}:${to.port}`} id={to.id} port={to.port} onSettings={to.id === ROUTER ? onSettings : undefined} {...sheet} />
      )}
    </SwitchedSheet.Provider>
  )
}
