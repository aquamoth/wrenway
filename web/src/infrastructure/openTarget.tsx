// Opening the sheet of a device or an item of infrastructure that follows from itself to another
// (./follow.ts): the sheet it follows to takes its place. The router's has the row that shows the
// Settings tab. On the Network tab and the Devices tab.
import type { TabProps } from '../daily/tab'
import { DeviceSheet } from '../devices/DeviceSheet'
import { useOpenSheet } from '../ui/sheets'
import type { Follow, Target } from './follow'
import { InfrastructureSheet } from './InfrastructureSheet'
import { ROUTER } from '../pages/network/tree'

/** Opens the sheet of `target`; `onFollow` hears each one followed to, such as to move the map's focus. */
export function useOpenTarget(go: TabProps['go'], onFollow?: Follow): (target: Target) => void {
  const openSheet = useOpenSheet()
  const open = ({ kind, id, port }: Target) =>
    openSheet((sheet) => {
      const follow = (to: Target) => {
        sheet.onClose()
        onFollow?.(to)
        open(to)
      }
      return kind === 'device' ? <DeviceSheet id={id} follow={follow} {...sheet} /> : <InfrastructureSheet id={id} port={port} onSettings={id === ROUTER ? () => go('settings') : undefined} follow={follow} {...sheet} />
    })
  return open
}
