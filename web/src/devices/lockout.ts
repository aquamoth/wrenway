// The lockout rules (docs/design/rest-api.md, "Lockout rules"), as the page tells them before a tap:
// nobody moves the device they are using (`status.this_device`) into an access group where it would
// no longer reach the appliance's management, pauses it, forgets it, or pauses the access group it is in. A
// control that would ask for such a change is shown disabled, with the reason, rather than offered
// and refused. The core still refuses each of them (`cuts_your_own_access`), in the same words.
//
// The core judges a move by how the device would be routed once activated: it reaches the
// management only in a group with management access (`spec.management`; never the Black hole) that
// isn't paused, while the device itself isn't paused either. Each function gives the reason a
// change is ruled out, or `undefined` when it may be made.
import type { Device, Group } from '../api/client'

/** Why the device can't be moved to `group`. */
export function moveRuledOut(device: Device, group: Group): string | undefined {
  if (!device.status.this_device || group.id === device.spec.group) return undefined
  if (group.spec.management && !group.spec.paused && !device.spec.paused) return undefined
  return `"${device.spec.name}" is the device you are using: moving it to access group "${group.spec.name}" could cut you off, so you can't move it.`
}

/** Why the device can't be paused. Resuming it is never ruled out. */
export function pauseRuledOut(device: Device): string | undefined {
  if (!device.status.this_device || device.spec.paused) return undefined
  return `"${device.spec.name}" is the device you are using: pausing it would cut you off, so you can't pause it.`
}

/** Why `group` can't be paused, given every device. Resuming it is never ruled out. */
export function groupPauseRuledOut(group: Group, devices: Device[] | undefined): string | undefined {
  const mine = devices?.find((d) => d.status.this_device)
  if (!mine || mine.spec.group !== group.id || group.spec.paused) return undefined
  return `The device you are using, "${mine.spec.name}", is in access group "${group.spec.name}": pausing the group would cut you off, so you can't pause it.`
}

/**
 * Why the device can't be forgotten, given Untrusted (`untrusted`): forgotten, it comes back at once
 * as a new device, in Untrusted, so this device keeps the management only while Untrusted has
 * management access and isn't paused.
 */
export function forgetRuledOut(device: Device, untrusted: Group | undefined): string | undefined {
  if (!device.status.this_device) return undefined
  if (untrusted?.spec.management && !untrusted.spec.paused) return undefined
  return `"${device.spec.name}" is the device you are using: forgetting it could cut you off, so you can't forget it.`
}
