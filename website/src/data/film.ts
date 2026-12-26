// The introduction film: its chapters, by the second they begin at, and its words.

export interface Chapter {
  at: number
  title: string
}

export const FILM_LENGTH = 142

export const CHAPTERS: Chapter[] = [
  { at: 0, title: 'Sunday afternoon' },
  { at: 20, title: 'What the kids use' },
  { at: 30, title: 'Bedtime' },
  { at: 49, title: 'A friend comes over' },
  { at: 63, title: 'Just one more game' },
  { at: 78, title: 'The TV' },
  { at: 98, title: 'While you sleep' },
  { at: 117, title: 'Your next router' },
]

export const WORDS: string[] = [
  'There’s school tomorrow. Your kid’s in the middle of a game. And you’ve got some work to finish.',
  'So how do you turn off their internet at eight thirty and keep yours on? Do it the Wren way. You set the schedule from your phone.',
  'With usage reports turned on for Kids, you can see which services they’ve used this week, and roughly how long they’ve spent on each.',
  'Let’s give their internet a bedtime. Eight thirty in the evening, until seven the next morning. Sunday through Thursday. That leaves Friday and Saturday nights free. You can block adult sites with an optional plugin.',
  'A friend’s come over to play. Open the Kids group and show them the code. One scan, and they’re on the Wi-Fi, with the same rules as your kids.',
  'It’s almost bedtime. But they’re in the middle of a game. Another thirty minutes? One tap. Just for tonight. Tomorrow, it’s back to eight thirty.',
  'Your smart TV needs the internet to stream a movie. But does it need to know about your work computer? Give your smart devices a group of their own. You can still control them from your phone, while Wrenway keeps them from exploring the rest of your network.',
  'A router can keep working for years after its security updates stop. Wrenway checks for updates at night, and installs them automatically. While you sleep.',
  'You might already own your next router. An old laptop. A mini PC. Or a Raspberry Pi Five. Wrenway is router software, free for home use. Try it today, straight from a USB stick. No installation needed.',
]
