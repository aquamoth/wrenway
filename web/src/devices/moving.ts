// A device on its way to the subnet it is served from (#197), in words: after a move, Activate, or its
// group being given another subnet, it keeps its old address until it asks again, which it has done
// by `moving.by` at the latest. Until then it is moving; past then it didn't follow, which is a
// warning. The state goes in the line that says whether it is online, never in a line of its own.
import type { Schemas } from '../api/client'

export type Moving = Schemas['Moving']

/** The wall time of a moment, as the appliance gives it in its own time zone: "12:02". */
export const clockTime = (moment: string) => moment.split('T')[1]?.slice(0, 5) ?? moment

/** A device's status line while it moves to `group`: "Moving to Visitors · new address by 12:02", or, past then, "Still on its old address". */
export function movingLine(moving: Moving, group: string): string {
  return moving.overdue ? 'Still on its old address' : `Moving to ${group} · new address by ${clockTime(moving.by)}`
}

/** The quiet mark under a device on the map while it moves: "moving, by 12:02", or, past then, "not moved". */
export function movingMark(moving: Moving): string {
  return moving.overdue ? 'not moved' : `moving, by ${clockTime(moving.by)}`
}

/** The warning on a device's sheet once it is past `moving.by` and still on its old address: why, and the fix. */
export function overdueWarning(group: string): { why: string; fix: string } {
  return {
    why: `It didn't take its new address in ${group}: it still holds its old one, which no longer answers.`,
    fix: 'Reconnect it to the network, or restart it, so that it asks for an address again.',
  }
}
