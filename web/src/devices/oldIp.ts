// A device still on an old IP (#321, part of #316): online at an address another DHCP server
// handed out, once that server is silenced and the router serves its own range again, as the core
// tells (`status.old_ip`). Asking again gets it one of the router's, and reconnecting makes it
// ask. Wherever the device is shown it says so, in one line: its row in every list (the wizard's
// Devices step too, where a row has no other status line), its sheet, and on the map, where its
// mark says it short and orange.

/** What a device on an old IP says, in its row and on its sheet. */
export const OLD_IP = 'Old IP: unplug it and plug it in again.'

/** What its mark on the map says after its group. */
export const OLD_IP_MARK = 'old IP'
