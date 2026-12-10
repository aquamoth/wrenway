// How a device is drawn wherever it shows (its row, its sheet, the Network tab's map, Wi-Fi clients):
// the icon its spec names (#223), drawn by ./DeviceIcon.tsx, or, with none or one the web UI doesn't
// know, its default: the logo of the system it likely runs, where the appliance guesses one
// (`status.likely_os`, #224), and otherwise the plain device. Plain data, no React: the build reads it
// too (src/icons/bundled.ts), to put these icons in the main bundle.
//
// The system's logo, not a kind of device: the guess is of the system alone, and Android runs on
// phones, tablets and TVs alike, Windows on desktops and laptops. A Linux whose distribution isn't
// told gets a neutral terminal, since Tabler has no logo for Linux itself, and a distribution's logo
// is never shown for another one.

/** A device's icon while it has none of its own, and the appliance guesses no system. */
export const DEVICE_ICON = 'tabler:devices'

/** A device's icon while it has none of its own, by the system it likely runs (`status.likely_os`). */
export const OS_ICONS: Record<string, string> = {
  windows: 'tabler:brand-windows',
  macos: 'tabler:brand-apple',
  ios: 'tabler:brand-apple',
  android: 'tabler:brand-android',
  linux: 'tabler:terminal-2',
  ubuntu: 'tabler:brand-ubuntu',
  debian: 'tabler:brand-debian',
}

/** A device's default icon: its likely system's, or the plain device's. */
export function defaultDeviceIcon(os?: string | null): string {
  return (os && Object.hasOwn(OS_ICONS, os) && OS_ICONS[os]) || DEVICE_ICON
}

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
