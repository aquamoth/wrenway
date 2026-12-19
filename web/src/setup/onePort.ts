// A box with one port (#278): that port is the internet's, and its LAN side is its own radio, so no
// cable goes to anything on it. The wizard's words fit it: the check names its one port, the Ready
// step says only how to hand over from the setup Wi-Fi, and a restore doesn't ask to replug a cable.
// The core leaves its Your network step out (`setup.status.steps`).
import { useLive } from '../api/live'
import { ROUTER } from '../pages/network/tree'

/** Whether the box has one port, as the WAN's list of the box's ports says; `false` until it has said. */
export function useOnePort(): boolean {
  return useLive('wans')?.[0]?.status.ports.length === 1
}

/** Whether the device this page is on is on the router's own Wi-Fi, as far as the appliance can tell: it has no cable to the router. */
export function useOnRouterWifi(): boolean {
  const at = useLive('devices')?.find((d) => d.status.this_device)?.status.attachment_point
  return at?.item === ROUTER && at.port == null
}
