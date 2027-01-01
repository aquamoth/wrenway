// Following, from an item's sheet to another item on the network map (#172, #173): the map's focus
// moves there and the sheet switches to it. The Network tab and the Devices tab's infrastructure hand a
// sheet they open a `Follow` (openTarget.tsx); a sheet opened anywhere else gets none, and opens what it names as a sheet over itself instead, or shows the
// name plain (FollowLink.tsx).

/** Where to follow to: a device, or an item of infrastructure, by its id; for a hub, the port the cable arrives on, which its port panel opens on. */
export type Target = { kind: 'device' | 'item'; id: string; port?: number }

/** Switches the sheet to `to`'s, and on the map moves the focus there. */
export type Follow = (to: Target) => void
