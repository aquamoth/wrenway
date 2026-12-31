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
    title: 'Set up your router',
    summary: 'Use your phone to set the router password, name your Wi-Fi and get connected.',
    steps: [
      { title: 'Join the router', say: 'On your phone, join the Wi-Fi whose name starts with Wrenway. Tap Continue. Expect a certificate warning the first time.' },
      { title: 'Check the connection', say: 'Tap Set up. If your connection supplies an address automatically, Wrenway finds the internet port.' },
      { title: 'Save the router password', say: 'Tap Next. You’ll need this Admin password to change settings. Tap Copy and save it somewhere safe.' },
      { title: 'Name your Wi-Fi', say: 'Now name your Wi-Fi. This password’s the one to give the family.' },
      { title: 'Name the television', say: 'Under Your devices, tap the television. Call it Living room TV. Tap Done.' },
      { title: 'Join the new Wi-Fi', say: 'Tap Activate, then Copy password. Join Red Cottage on your phone and come back to this page.' },
    ],
    more: [
      'The film shows a box with a radio of its own, as a Raspberry Pi 5 has. A PC whose Wi-Fi card can serve a Wi-Fi is set up the same way. Any other is set up over a cable, and its Wi-Fi page comes once there is an access point.',
      'This box also has a second network port, with a television on it. With only the internet cable plugged in, your list may hold just your phone. Carry on, and name the rest once they have joined.',
      'Your browser warns once about the certificate, because the router makes its own. Accept it to go on.',
      'The setup Wi-Fi has no password: do the setup in one go, and the box is yours once the admin password is saved.',
      'It works with internet connections that hand out an address by themselves. A connection with a login (PPPoE) isn’t supported yet.',
    ],
  },
  {
    id: 'groups',
    title: 'Put devices in groups',
    summary: 'Move a new phone into Kids, make a group for household gadgets and pause a whole group.',
    steps: [
      { title: 'Find the new phone', say: 'On Home, tap the amber strip. Here’s a new phone in Untrusted. It gets slow internet.' },
      { title: 'Name the phone', say: 'Once you know whose it is, tap the phone. Type Kids’ phone. Tap the little picture and choose a cat.' },
      { title: 'Move it to Kids', say: 'Tap Kids. The rules change straight away, even while the phone’s waiting for its new address.' },
      { title: 'Make a group', say: 'In Family, tap New group. Type Things and tap Create. Open the Home group, tap Robot vacuum and choose Things. Do the same for the doorbell and heat pump.' },
      { title: 'Pause and resume', say: 'Beside Kids, tap Pause. That stops everything passing through the router for that group until you tap Resume.' },
    ],
    more: [
      'Kids is a group this family made earlier. To make yours, open Family and tap New group.',
      'The router enforces groups on everything that passes through it. Two devices on the same ordinary switch or access point can still reach each other: each device’s page says how well it is kept apart, Strong or Weak.',
      'Home may reach the devices in the other groups, and none of them may reach Home. You change that under Connections, on the Family tab.',
      'A phone that changes its private Wi-Fi address counts as a new device, and lands in Untrusted.',
    ],
  },
  {
    id: 'bedtime',
    title: 'Set an internet bedtime',
    summary: 'Choose when the kids’ internet goes off overnight and give them an extra half hour when you need to.',
    steps: [
      { title: 'Choose the group', say: 'In Family, tap New schedule. Call it Bedtime. Now tap Kids. That’s the group we’re putting to bed.' },
      { title: 'Set the nights and times', say: 'Choose the evenings it starts. Here, Sunday to Thursday. Under Off from, put half past eight. Under Back on, seven in the morning. Tap Create.' },
      { title: 'Check the Kids row', say: 'At half past eight, look under Kids. Internet off. Even a download already running stops.' },
      { title: 'Allow another half hour', say: 'For one more episode, open Bedtime and tap plus thirty minutes online. At five past nine, off it goes again.' },
      { title: 'Check the next bedtime', say: 'At seven they’re back online. And tonight’s Bedtime is still half past eight.' },
    ],
    more: [
      'Kids is a group this family made earlier. To make yours, open Family and tap New group.',
      'You can also delay tonight by 30 minutes at a time, skip it, or end it early.',
      'Only the internet goes off: what the group could reach at home, it still reaches.',
      'It is a habit, not a lock. A phone that changes its private Wi-Fi address counts as new, so let the schedule cover Untrusted too.',
    ],
  },
  {
    id: 'map',
    title: 'Read your network map',
    summary: 'Place devices on your floor plan, check a slow cable and see which group is using the internet.',
    steps: [
      { title: 'Follow a connection', say: 'Open Network. Wrenway draws the map for you. There’s the guest’s phone joining the Wi-Fi.' },
      { title: 'Add your floor plan', say: 'Tap Arrange, then Add floor plan. Choose a picture of your ground floor.' },
      { title: 'Put the television in place', say: 'Wrenway knows the television’s plugged in. You know which corner it’s in. Drag it there and tap Done.' },
      { title: 'Check a slow cable', say: 'That cable’s slower than both ends can manage. Tap Router. There’s the port to check. Try another cable, or another port.' },
      { title: 'Check internet use', say: 'On Home, tap Traffic. Scroll down to Usage and tap Download. Tap Kids to see their total for the month.' },
    ],
    more: [
      'It places devices on the router’s own ports and Wi-Fi, and on switches and access points it can read. Where it can’t tell, it says so.',
      'A plan is a picture you already have: PNG, JPEG or WebP, up to 10 MB. Several plans lie side by side on the same map.',
      'Which sites a group uses is counted only if you turn it on for that group. The traffic page shows amounts and speeds.',
    ],
  },
  {
    id: 'adopt',
    title: 'Set up a switch',
    summary: 'Let Wrenway set up a compatible switch and use your phone to turn the power off and on at one port.',
    steps: [
      { title: 'Find the switch', say: 'A switch gives you more sockets for network cables. Open Network and plug in a model Wrenway knows, still on its factory settings.' },
      { title: 'Let Wrenway set it up', say: 'Tap Adopt. Give the router about half a minute to set up the switch.' },
      { title: 'Check the result', say: 'Wait for Adopted. To see the switch’s own password, tap the eye beside Admin password.' },
      { title: 'Control one socket', say: 'On this model, socket number two supplies power to Upstairs Wi-Fi through the cable. That’s what PoE means. Tap to turn it off, then back on.' },
      { title: 'Stop managing the switch', say: 'To stop Wrenway looking after this switch, tap Un-adopt. Read the message, then tap Un-adopt again.' },
    ],
    more: [
      'Before you turn a socket off, make sure your own phone isn’t on the access point it powers. The power doesn’t come back by itself.',
      'Before step four, the cable of Upstairs Wi-Fi was moved from the router to socket two on the switch.',
      'Tried on real hardware: Zyxel GS1900-10HP, Netgear GS108T v1, Zyxel NWA50AX PRO, and one access point running OpenWrt 25.12. Their sibling models are offered as untested.',
      'Used equipment has to be factory reset first.',
      'Any other switch or access point still works. The router just can’t set it up for you.',
    ],
  },
  {
    id: 'undo',
    title: 'Restore earlier settings',
    summary: 'See when Wrenway puts the old Wi-Fi password back and how to restore a previous setup from History.',
    steps: [
      { title: 'Change the password', say: 'From Home, open Wi-Fi. Tap Edit beside Wi-Fi password, enter a new one and tap Change Wi-Fi.' },
      { title: 'Rejoin by hand', say: 'Now rejoin by hand with the new password. If any signed-in page reaches the router within ninety seconds, the change stays.' },
      { title: 'Watch the password revert', say: 'This time, no page gets through. At zero, the router puts the old password back.' },
      { title: 'Choose an earlier setup', say: 'On Home, tap History. Choose from the last hundred changes. Tap twenty-three, then Roll back to revision twenty-three. That restores the settings you had then.' },
      { title: 'Return to the later setup', say: 'To get back to the settings we just had, choose twenty-six and roll back to that one.' },
    ],
    more: [
      'This changes the Wi-Fi that Wrenway runs: the box’s own, or an access point it has set up. Any other access point keeps its password until you change it there.',
      'There is no button to press when it worked: any page you are signed in to that reaches the router again keeps the change. After a new Wi-Fi password, that means joining again within the ninety seconds.',
      'It guards your way to the router, not the internet itself. If a change breaks something else, History is the way back.',
      'The page lets you go back to any of the last hundred changes.',
    ],
  },
]

export const lesson = (id: string) => LESSONS.find((l) => l.id === id)
