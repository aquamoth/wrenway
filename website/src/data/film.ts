// The introduction film: its chapters, by the second they begin at, and its words.

export interface Chapter {
  at: number
  title: string
}

export const FILM_LENGTH = 136

export const CHAPTERS: Chapter[] = [
  { at: 0, title: 'The job' },
  { at: 21, title: 'What you’ve taken on' },
  { at: 37, title: 'Your router' },
  { at: 45, title: 'The map' },
  { at: 56, title: 'Rules for each group' },
  { at: 76, title: 'Bedtime' },
  { at: 92, title: 'When a change goes wrong' },
  { at: 107, title: 'Morning' },
]

export const WORDS: string[] = [
  'When the Wi-Fi stops working, does everyone in the house look at you?',
  'Funny. I don’t remember you ever applying for that job.',
  'Well, let’s have a look at what you’ve taken on.',
  'There are the phones, of course. The television. Even the doorbell’s online. And upstairs, tucked up in bed, a tablet that’s still wide awake.',
  'Wrenway is software for your home router. You manage it from a web page.',
  'It draws a map of your network. Add your own floor plan and drag each device into place.',
  'One Wi-Fi password. Different rules for Home, for Visitors, and for a group you make yourself. Things.',
  'A phone the router hasn’t seen before gets slow internet. Know whose it is? Move it to Visitors.',
  'At eight thirty, the kids’ schedule turns their internet off.',
  'One more episode? One tap gives them half an hour. Then it goes off again.',
  'Suppose a risky change cuts off every signed-in device. If none can reach the router for ninety seconds, it puts the old settings back.',
  'Wrenway runs on a computer of your own. Your traffic history stays on the router. No account with us.',
  'As for the job of waking everyone up, I think we have a volunteer.',
]
