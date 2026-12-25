// The story the reader scrolls through: one evening, night and morning in the miniature house.
// The pictures are one camera move (public/media/night): `at` is the frame that belongs to an hour's
// words when they stand in the middle of the screen, and `run` how many screens of scrolling lead
// on to the next hour.

export interface Hour {
  id: string
  time: string
  title: string
  text: string
  at: number
  run: number
  /** A silent recording of the real product (public/media/clips/<clip>.mp4), and what it shows. */
  clip?: { name: string; label: string }
}

/** Frames in the whole move, first to last. */
export const FRAMES = 288

export const NIGHT: Hour[] = [
  {
    id: 'dusk',
    time: '17:40',
    title: 'Everyone comes home',
    text: 'Phones, a television, a doorbell, a robot that vacuums. By dinner, most rooms are talking to the internet.',
    at: 6,
    run: 2,
  },
  {
    id: 'map',
    time: '18:05',
    title: 'You can see it',
    text: 'The network map draws itself: what is online, and which port or Wi-Fi it hangs off. Put your own floor plan behind it, and drag each thing to its room.',
    at: 100,
    run: 1.5,
    clip: { name: 'map', label: 'The network map with a drawing of each floor behind it. The devices are dragged to their rooms.' },
  },
  {
    id: 'groups',
    time: '18:30',
    title: 'Everyone gets a place',
    text: 'One Wi-Fi name and one password for the whole home. The router knows each device, and gives it the rules of its own group.',
    at: 140,
    run: 1.25,
    clip: { name: 'groups', label: 'The Family tab on a phone, with a card for each group.' },
  },
  {
    id: 'stranger',
    time: '19:12',
    title: 'Someone at the door',
    text: 'A device it has never met lands in Untrusted: slow internet, and the router lets it through to nothing else. One tap says where it belongs.',
    at: 163,
    run: 1.25,
    clip: { name: 'stranger', label: 'An unknown phone on the Home tab, moved to Visitors with a tap.' },
  },
  {
    id: 'bedtime',
    time: '20:30',
    title: 'One more episode',
    text: 'Bedtime is a schedule. When there is just one more episode, give it thirty more minutes. Then it ends by itself, and tomorrow is as planned.',
    at: 186,
    run: 1.25,
    clip: { name: 'bedtime', label: 'Thirty more minutes online for a group whose bedtime has begun.' },
  },
  {
    id: 'slip',
    time: '23:48',
    title: 'You change something, and lock yourself out',
    text: 'It happens. If no page you are signed in to can reach the router any more, it waits ninety seconds and puts the old settings back.',
    at: 214,
    run: 1.25,
    clip: { name: 'undo', label: 'The page loses the router after a change. Ninety seconds later the router has undone the change by itself, and says so.' },
  },
  {
    id: 'update',
    time: '03:00',
    title: 'It tries, before it trusts',
    text: 'New versions and security fixes come at night, by themselves. Each gets one try: it is kept only after three healthy minutes and one real connection out and back. If it doesn’t start properly, the old one returns.',
    at: 234,
    run: 1.5,
  },
  {
    id: 'dawn',
    time: '06:30',
    title: 'Morning',
    text: 'Everything is where you left it.',
    at: 280,
    run: 1,
  },
]
