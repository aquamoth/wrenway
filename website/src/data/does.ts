// What Wrenway does, in short: only what a merged build does today. The three tasks with a picture
// are in components/Does.astro; these are the rest (components/More.astro).

export interface Feature {
  name: string
  text: string
}

export const MORE: Feature[] = [
  { name: 'Pause the internet', text: 'For one device, or a whole group at once.' },
  { name: 'Add a friend’s phone with a code', text: 'They scan it to join the Wi-Fi, in the same group as your kids.' },
  { name: 'See time spent per site', text: 'Which sites a group uses, and roughly for how long. Off until you turn it on.' },
  { name: 'Block adult sites', text: 'For the groups you choose, with a plugin.' },
  { name: 'Keep devices apart', text: 'Use the TV from your phone, but block the TV from your work computer. Devices on the same ordinary switch or access point can still reach each other.' },
  { name: 'Automatic updates', text: 'Installed at night, or at the time you choose. If a new version doesn’t start properly, the old one comes back.' },
  { name: 'Test and limit speed', text: 'See which device is using the most right now, and set a speed limit for the devices in a group.' },
  { name: 'Undo', text: 'Go back to how things were before any of the last hundred changes.' },
  { name: 'Connect to your home from outside', text: 'Through Tailscale, with a plugin. No port is opened.' },
]
