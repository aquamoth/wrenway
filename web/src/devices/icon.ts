// How a device is drawn wherever it shows (its row, its sheet, the Network tab's map, Wi-Fi clients):
// the icon its spec names (#223), drawn by ./DeviceIcon.tsx, or, with none or one the web UI doesn't
// know, the default for a device. (#224 will make the default the one for the device's operating
// system, where the appliance knows it.) Plain data, no React: the build reads it too
// (src/icons/bundled.ts), to put these icons in the main bundle.

/** A device's icon while it has none of its own. */
export const DEVICE_ICON = 'tabler:devices'

/** The icons the picker offers first for a device, before anything is searched. */
export const LIKELY_DEVICE_ICONS = [
  'tabler:device-desktop',
  'tabler:device-laptop',
  'tabler:device-mobile',
  'tabler:device-tablet',
  'tabler:device-tv',
  'tabler:device-gamepad-2',
  'tabler:device-speaker',
  'tabler:printer',
  'tabler:camera',
  'tabler:device-watch',
  'tabler:lamp',
  'tabler:plug',
]
