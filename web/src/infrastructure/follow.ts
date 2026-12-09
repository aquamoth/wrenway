// Following, from an item's sheet to another item on the network map (#172, #173): the map's focus
// moves there and the sheet switches to it. The Network tab hands a sheet it opens a `Follow`; a sheet
// opened anywhere else gets none, and opens what it names as a sheet over itself instead, or shows the
// name plain (FollowLink.tsx).

/** Where to follow to: a device, or an item of infrastructure, by its id; for a hub, the port the cable arrives on, which its port panel opens on. */
export type Target = { kind: 'device' | 'item'; id: string; port?: number }

/** Moves the map's focus to `to`, and switches the sheet to its. */
export type Follow = (to: Target) => void
