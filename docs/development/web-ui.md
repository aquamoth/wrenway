# Conventions: the web UI

The web UI's tabs, bottom sheets, and the parts devices and access groups share. Part of the conventions this build set, listed in [`development.md`](../development.md#conventions-this-build-set): later slices follow them, so the parts keep fitting together.

## A tab of the daily view

A tab of the daily view is a folder in `web/src/pages/` with its page, which gets `TabProps` (`go(tab)` shows another tab), its id in `TabId` (`web/src/daily/tab.ts`), and an entry in `TABS` in `web/src/daily/Daily.tsx`. Each tab's page is made of small components, one per card or section, in the order it shows them: something new on a tab is a component of its own, in a file of its own, and one line in that list (a new section of the Family tab, such as the schedules, goes under the groups; a card or tile on Home, beside the others, in `pages/home/`). A tab with nothing yet still exists, showing only its title.

## Bottom sheets

are opened with `useOpenSheet()` (`web/src/ui/sheets.tsx`), in the daily view and on every step of the wizard (each holds a `SheetHost`, so its sheets go with it), handing over how to draw one: `openSheet((sheet) => <GroupSheet id={id} {...sheet} />)`. A sheet component takes `SheetProps` and the id of its item, reads the item live by that id, and puts a `<BottomSheet>` around its content. Sheets stack: a device opened from its group's sheet slides up over it, and Esc dismisses only the top one. A new kind of sheet needs no registry: a component, opened where it is needed.

## Writes in the web UI

go through `write(api.PATCH(…))` (`web/src/api/write.ts`): it shows a refusal in the appliance's words in the notification bar, as a request that didn't get through in the client's, and answers `{ data, refusal, response }`. A control that shows the appliance's refusal in itself (a field or a port outlined red, a primary button that says what it needs) writes `IN_PLACE`, so only a request that didn't get through goes to the bar; one no control waits for writes `SILENT`. A value saved step by step, such as a list of chips, keeps its steps with `usePending()` (`web/src/ui/pending.ts`), so quick taps build on each other while the appliance hasn't answered.

## Devices and access groups in the web UI

have their shared parts in `web/src/devices/` and `web/src/groups/`, used by every tab and by the wizard where they fit: `DeviceRow` (name, tagged "this device" on the caller's own, online or offline in its status line, the group's pill where a list mixes groups, chevron), `DeviceList` (rows in a card, or a line while there are none), `DeviceSheet` (on the wizard's Devices step, `firstBoot`: no status line, and a sheet that only renames and places the device, with Done), `GroupChooser` (the access group a device is in, one choice per group, which moves it at once: on the daily view's device sheet and the Devices step's), `GroupSheet`, `GroupPill`, `AccessLine` (a group's `status.access` as a dot and words, one entry per kind in `ACCESS`, so a new kind fails the build until it has one) and `AccessDot` (the dot alone, on the choice of a group whose access is stopped in `GroupChooser`), `GroupPause` and `DevicePause` (the pause buttons, on `PauseButton` in `web/src/ui/`: its colour is the state, green or red, its label what a tap does, and it keeps its size, so nothing moves), `useGroups()`/`useGroup(id)` (the live groups), and `lookOf(id)` (how a built-in group looks: its icon, its pill colour, and the words its sheet and its devices' sheets say about it). A sheet is made of small components (head, notice, details or devices), in order: **a control for a device or a group** (a pause button, a move) goes in its sheet under the head; a group's card on the Family tab (`pages/family/GroupCard.tsx`) has room right of its name for one, which sits above the card's stretched button with `relative z-10`.

