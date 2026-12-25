// The introduction film: its chapters, by the second they begin at, and its words.

export interface Chapter {
  at: number
  title: string
}

export const FILM_LENGTH = 122

export const CHAPTERS: Chapter[] = [
  { at: 0, title: 'This is a wren' },
  { at: 22, title: 'A box nobody dares to touch' },
  { at: 42, title: 'See it' },
  { at: 56, title: 'Everyone gets a place' },
  { at: 78, title: 'One more episode' },
  { at: 92, title: 'If you slip' },
  { at: 106, title: 'Yours' },
]

export const WORDS: string[] = [
  'This is a wren.',
  'It weighs about as much as a coin. It builds more than one nest. And it notices… everything.',
  'We think a router should be like that.',
  'Because your home is full of things that talk to the internet. Phones. A television. A doorbell. The tablet that should have been asleep an hour ago.',
  'And in the middle of it all: a box, that nobody dares to touch.',
  'Wrenway turns that box into something you can see. What is in your home, and what it hangs off, drawn by itself, as it is right now.',
  'Everyone gets a place. The family in one group. Guests in another. And the things that only beep and vacuum, in a third.',
  'Something it has never met before waits at the door, on a slow line, until you say where it belongs.',
  'Bedtime is no longer an argument. It’s a schedule. And when there is just one more episode: thirty more minutes. Then it ends by itself.',
  'And if you change something late at night, and lock yourself out? Wait ninety seconds. If nobody can reach the router any more, it puts the old settings back.',
  'It runs on a small computer of your own. No account with us. No subscription. No cloud in between. And anyone can read how it works.',
  'Wrenway. Small bird. Whole house.',
]
