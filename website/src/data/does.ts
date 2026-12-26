// What Wrenway does, in short: only what a merged build does today.

export interface Feature {
  name: string
  text: string
  /** The lesson that shows it (data/lessons.ts). */
  lesson?: string
}

export const DOES: { title: string; features: Feature[] }[] = [
  {
    title: 'For the family',
    features: [
      { name: 'Internet bedtime', text: 'Off at half past eight on school nights, back on in the morning. Half an hour more is one tap.', lesson: 'bedtime' },
      { name: 'Pause', text: 'Stop the internet for one device, or for all the kids’ devices at once.', lesson: 'groups' },
      { name: 'Time per site', text: 'Which sites the kids use, and roughly for how long. Off until you turn it on for a group.' },
      { name: 'Adult sites blocked', text: 'For the groups you choose, with a plugin.' },
      { name: 'Friends join with a code', text: 'They scan it, and get the same rules as your kids.' },
    ],
  },
  {
    title: 'For the network',
    features: [
      { name: 'A map that draws itself', text: 'What is online, and where it is plugged in. Put your own floor plan behind it.', lesson: 'map' },
      { name: 'Unknown devices kept apart', text: 'A new device gets slow internet and nothing else, until you say whose it is.', lesson: 'groups' },
      { name: 'You decide who reaches what', text: 'Your phone may reach the TV. The TV doesn’t have to reach your work computer.' },
      { name: 'Switches and access points', text: 'It sets up the models it knows, and keeps their firmware up to date.', lesson: 'adopt' },
      { name: 'Speed and traffic', text: 'Test your internet, and see which device uses the most.' },
    ],
  },
  {
    title: 'For your peace of mind',
    features: [
      { name: 'Updates by itself', text: 'At night. If a new version doesn’t start properly, the old one comes back.' },
      { name: 'Can’t lock you out', text: 'If a change cuts you off from the router, it is undone after 90 seconds.', lesson: 'undo' },
      { name: 'History', text: 'Go back to how things were before any of the last hundred changes.', lesson: 'undo' },
      { name: 'No account with us', text: 'No subscription, and nothing about your home leaves it.' },
      { name: 'Home from anywhere', text: 'Through Tailscale, with a plugin. No port is opened.' },
    ],
  },
]
