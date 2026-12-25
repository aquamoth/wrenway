// The short films that teach. The words are the narrator's, word for word: a film's captions are
// made from the same lines. The films show the real product on its hardware simulator.

export interface Step {
  title: string
  say: string
}

export interface Lesson {
  id: string
  title: string
  summary: string
  steps: Step[]
  /** What the film has no time for: limits and details, true today. */
  more: string[]
}

export const LESSONS: Lesson[] = [
  {
    id: 'setup',
    title: 'From box to Wi-Fi',
    summary: 'The first start, from a phone: internet, password, Wi-Fi, and who is already here.',
    steps: [
      { title: 'Join it', say: 'Start the box, and it puts up a Wi-Fi of its own. Join it with your phone, and the setup opens.' },
      { title: 'Find the internet', say: 'First it looks for the internet. You don’t have to say which port is which. It tries them all.' },
      { title: 'A password', say: 'It suggests an admin password made of plain words. Keep it, or write your own.' },
      { title: 'Your Wi-Fi', say: 'Then your Wi-Fi. One name and one password, for the whole home.' },
      { title: 'Who is here', say: 'Everything it has heard so far is on the list already. Name the ones you know.' },
      { title: 'Activate', say: 'And then: Activate. From here on, the router looks after the house.' },
    ],
    more: [
      'The film shows a box with a radio of its own, as a Raspberry Pi 5 has. A PC is set up the same way, over a cable.',
      'Your browser warns once about the certificate, because the router makes its own. Accept it to go on.',
      'The setup Wi-Fi has no password: do the setup in one go, and the box is yours once the admin password is saved.',
      'It works with internet connections that hand out an address by themselves. A connection with a login (PPPoE) isn’t supported yet.',
    ],
  },
  {
    id: 'groups',
    title: 'Everyone in their place',
    summary: 'Something new turns up. Name it, give it an icon, and say where it belongs.',
    steps: [
      { title: 'Something new', say: 'Something new has turned up. It’s in Untrusted: it has internet, but slowly, and the router lets it through to nothing else.' },
      { title: 'Give it a name', say: 'Tap it, and give it a name you will recognise. And an icon. There are more than five thousand.' },
      { title: 'Say where it belongs', say: 'Then say where it belongs. The new rules apply at once.' },
      { title: 'A group of your own', say: 'Need a group of your own? Type a name, and it’s there. Its devices reach the internet and each other. The router doesn’t let them through to Home.' },
      { title: 'Pause', say: 'And every group has a pause button. One tap, and it’s quiet. One more, and everyone is back.' },
    ],
    more: [
      'The router enforces groups on everything that passes through it. Two devices on the same ordinary switch or access point can still reach each other: each device’s page says how well it is kept apart, Strong or Weak.',
      'Home’s devices don’t reach the other groups’ either. Keep the printer where the people who print are.',
      'A phone that changes its private Wi-Fi address counts as a new device, and lands in Untrusted.',
    ],
  },
  {
    id: 'bedtime',
    title: 'Bedtime, and one more episode',
    summary: 'A schedule for the internet, and what to do when someone asks nicely.',
    steps: [
      { title: 'A new schedule', say: 'Bedtime is a schedule. Give it a name, and say who it’s for.' },
      { title: 'Days and hours', say: 'Pick the days, and when the internet goes off and comes back. Overnight is fine.' },
      { title: 'It happens', say: 'When the time comes, it happens. The rest of the house doesn’t notice.' },
      { title: 'One more episode', say: 'One more episode? Thirty more minutes. The internet comes back now, and goes off again by itself.' },
      { title: 'Tomorrow', say: 'Tomorrow, everything is as you planned it. There is nothing to remember to change back.' },
    ],
    more: [
      'You can also delay tonight by 30 minutes at a time, skip it, or end it early.',
      'Only the internet goes off: what the group could reach at home, it still reaches.',
      'It is a habit, not a lock. A phone that changes its private Wi-Fi address counts as new, so let the schedule cover Untrusted too.',
    ],
  },
  {
    id: 'map',
    title: 'See your home as it is',
    summary: 'The network map, your own floor plan behind it, a slow cable, and who is using the internet.',
    steps: [
      { title: 'It draws itself', say: 'Nobody drew this map. The router works out what hangs off what, and keeps it up to date.' },
      { title: 'Tap anything', say: 'Tap anything, and it tells you what it is, where it’s plugged in, and how it’s doing.' },
      { title: 'Your floor plan', say: 'Put your own floor plan behind it, and drag things to where they really are.' },
      { title: 'A slow cable', say: 'When a cable into the router runs slower than it could, its line turns orange, and it says what to try.' },
      { title: 'Who is using it', say: 'And when the video call stutters, you can see which group is using the internet. Right now, or all of last year.' },
    ],
    more: [
      'It places devices on the router’s own ports and Wi-Fi, and on switches and access points it can read. Where it can’t tell, it says so.',
      'A plan is a picture you already have: PNG, JPEG or WebP, up to 10 MB. Several plans lie side by side on the same map.',
      'The router keeps amounts and speeds, never which sites or services a device used.',
    ],
  },
  {
    id: 'adopt',
    title: 'Let it set up the switch',
    summary: 'Plug in a switch it knows, tap Adopt, and leave the ports to the router.',
    steps: [
      { title: 'Plug it in', say: 'Plug in a switch it knows, fresh from the box, and it shows up on the map by itself.' },
      { title: 'Adopt', say: 'Tap Adopt. The router signs in, sets up the networks and the ports, and gives it a password of its own.' },
      { title: 'It checks', say: 'It reads everything back, to be sure. And the password is there, whenever you want to see it.' },
      { title: 'From now on', say: 'From now on it keeps the ports right. On this model you can turn a port’s power off and on from here, too.' },
      { title: 'Change your mind', say: 'Change your mind? Un-adopt it. The switch keeps working just as it is.' },
    ],
    more: [
      'Tried on real hardware: Zyxel GS1900-10HP, Netgear GS108T v1, Zyxel NWA50AX PRO, and one access point running OpenWrt 25.12. Their sibling models are offered as untested.',
      'Used equipment has to be factory reset first.',
      'Any other switch or access point still works. The router just can’t set it up for you.',
    ],
  },
  {
    id: 'undo',
    title: 'You can’t break it for long',
    summary: 'A change that goes wrong, ninety seconds of patience, and a history you can go back in.',
    steps: [
      { title: 'A risky change', say: 'Here is a change that could go wrong: a new password for the Wi-Fi.' },
      { title: 'Ninety seconds', say: 'It’s done at once. But the router doesn’t trust it yet. For ninety seconds it waits for a page you’re signed in to, to reach it again.' },
      { title: 'It goes back', say: 'Nobody can? Then it was a mistake, and the router puts the old password back by itself.' },
      { title: 'History', say: 'And every change lands in History, in plain words. Pick a moment, and go back to it.' },
      { title: 'Undo the undo', say: 'That’s a change as well. So you can undo the undo.' },
    ],
    more: [
      'There is no button to press when it worked: any page you are signed in to that reaches the router again keeps the change. After a new Wi-Fi password, that means joining again within the ninety seconds.',
      'It guards your way to the router, not the internet itself. If a change breaks something else, History is the way back.',
      'The page lets you go back to any of the last hundred changes.',
    ],
  },
]

export const lesson = (id: string) => LESSONS.find((l) => l.id === id)
