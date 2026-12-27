// An evening in the house, to click through. `at` is the second of public/media/house/evening.mp4
// that belongs to the hour. The film runs from dusk to night, and then the same way back.

export interface Hour {
  id: string
  time: string
  title: string
  text: string
  at: number
  /** What the picture of the product shows (src/assets/screens/<screen>.webp). */
  screen: string
  label: string
}

/** The film's length, there and back, in seconds. */
export const LENGTH = 472 / 24

const frame = (n: number) => (n - 6) / 24

export const EVENING: Hour[] = [
  {
    id: 'map',
    time: '18:05',
    title: 'See which devices are online',
    text: 'Every device in the house, and the group it is in.',
    at: frame(100),
    screen: 'devices',
    label: 'The Devices tab: laptops, tablets, the TV, a printer and more, each online and with its group.',
  },
  {
    id: 'groups',
    time: '18:30',
    title: 'Give groups their own rules',
    text: 'Everyone uses the same Wi-Fi password. The Kids group may connect to its own devices and the internet, nothing else.',
    at: frame(140),
    screen: 'kids',
    label: 'The group Kids: its schedule Bedtime, and what it may connect to, its own group and the internet.',
  },
  {
    id: 'stranger',
    time: '19:12',
    title: 'An unknown phone joins',
    text: 'The router’s Home page tells you. Until you put the phone in a group, it only gets slow internet.',
    at: frame(163),
    screen: 'new-on-home',
    label: 'The Home tab with a yellow notice: 1 untrusted device, phone-3f9a.',
  },
  {
    id: 'bedtime',
    time: '20:30',
    title: 'The kids’ internet goes off',
    text: 'By itself, on the nights you picked. The other groups stay online.',
    at: frame(186),
    screen: 'bedtime',
    label: 'The Family tab: Kids has the internet off, Bedtime until Thursday 07:00. The other groups are online.',
  },
  {
    id: 'update',
    time: '03:00',
    title: 'An update installs itself',
    text: 'If the new version doesn’t start properly, the router goes back to the one before.',
    at: frame(240),
    screen: 'updates',
    label: 'The Settings tab: Wrenway is up to date, and Automatic updates is on, at 03:00.',
  },
]
