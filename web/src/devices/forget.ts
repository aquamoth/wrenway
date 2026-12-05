// What Forget asks before it forgets a device, a switch or an access point (#178): its title names the
// item, and its text says what happens next, in the words of its kind.

export type ForgetKind = 'device' | 'switch' | 'access_point'

const KIND: Record<ForgetKind, { set: string; back: string }> = {
  device: { set: 'its access group', back: 'a new device in Untrusted' },
  switch: { set: 'its trust', back: 'a new, untrusted switch' },
  access_point: { set: 'its trust', back: 'a new, untrusted access point' },
}

/** The confirmation dialog's title and explanation for forgetting `name`, of kind `kind`. */
export function forgetQuestion(kind: ForgetKind, name: string): { title: string; text: string } {
  const { set, back } = KIND[kind]
  return {
    title: `Forget ${name}?`,
    text: `The router forgets its name, ${set} and everything else set for it. If it is still connected, or connects again, it comes back as ${back}. You can undo this in History.`,
  }
}
