// What Forget asks before it forgets a device (#178): its title names the device, and its text says
// what happens next. A switch or an access point has no Forget: it is untrusted instead (#208).

/** The confirmation dialog's title and explanation for forgetting the device `name`. */
export function forgetQuestion(name: string): { title: string; text: string } {
  return {
    title: `Forget ${name}?`,
    text: 'The router forgets its name, its access group and everything else set for it. If it is still connected, or connects again, it comes back as a new device in Untrusted. You can undo this in History.',
  }
}
