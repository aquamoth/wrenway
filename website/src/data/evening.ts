// An evening in the house, to click through. `at` is the second of public/media/house/evening.mp4
// that belongs to the hour. The film runs from dusk to night, and then the same way back.

export interface Hour {
  id: string
  time: string
  title: string
  text: string
  at: number
  /** A silent recording of the real product (public/media/clips/<clip>.mp4), and what it shows. */
  clip?: { name: string; label: string; ratio: string }
}

/** The film's length, there and back, in seconds. */
export const LENGTH = 472 / 24

const frame = (n: number) => (n - 6) / 24

export const EVENING: Hour[] = [
  {
    id: 'map',
    time: '18:05',
    title: 'See what is online',
    text: 'The map draws itself, and shows which port or Wi-Fi each thing is on.',
    at: frame(100),
    clip: { name: 'map', label: 'The network map with a drawing of each floor behind it. The devices are dragged to their rooms.', ratio: '824 / 394' },
  },
  {
    id: 'groups',
    time: '18:30',
    title: 'Everyone has a group',
    text: 'One Wi-Fi password for the whole home. The router knows each device and gives it its group’s rules.',
    at: frame(140),
    clip: { name: 'groups', label: 'The Family tab on a phone, with a card for each group.', ratio: '824 / 992' },
  },
  {
    id: 'stranger',
    time: '19:12',
    title: 'A new phone turns up',
    text: 'It gets slow internet and nothing else. One tap says where it belongs.',
    at: frame(163),
    clip: { name: 'stranger', label: 'An unknown phone on the Home tab, moved to Visitors with a tap.', ratio: '824 / 880' },
  },
  {
    id: 'bedtime',
    time: '20:30',
    title: 'Bedtime, or almost',
    text: 'The kids’ internet goes off by itself. One more episode? Give it thirty more minutes.',
    at: frame(186),
    clip: { name: 'bedtime', label: 'Thirty more minutes online for a group whose bedtime has begun.', ratio: '824 / 600' },
  },
  {
    id: 'update',
    time: '03:00',
    title: 'It updates while you sleep',
    text: 'A new version has to prove itself for three minutes, with a real connection to the internet. If it doesn’t start properly, the old one returns.',
    at: frame(240),
  },
]
