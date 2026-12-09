// A value a control saves as it is changed, in steps that can come faster than the appliance answers:
// a schedule's access groups or days, and any list of chips to come. Each step builds on the one
// before it, not on what the page last heard from the appliance, so two quick taps (Saturday, then
// Sunday) both count: built from the appliance's value, the second would undo the first.
//
// The control shows the value as changed meanwhile. One write is on its way at a time; the steps taken
// while it is make one more write, of the value they made, once it is answered. Once every write is
// answered, the control follows the appliance again: at once when it refused (it shows why,
// api/write.ts), so the steps built on what it refused go too; otherwise as soon as the appliance's
// value is the one saved, or next changes, as the live topic tells it.
import { useEffect, useReducer, useRef, useState } from 'react'

/** Whether two values are the same, as the appliance would have them. */
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/** The writes of one control's value; `usePending()` keeps one for a component. */
export class PendingValue<T> {
  /** The value as changed, while it differs from the appliance's: `undefined` while it doesn't. */
  private changed: { value: T } | undefined
  private sending = false
  /** The appliance's value, as the page last heard it. */
  private heardValue: T

  constructor(
    value: T,
    /** Saves a value; resolves `false` when the appliance refused it. */
    private readonly save: (next: T) => Promise<boolean>,
    /** Called whenever what the control shows changes. */
    private readonly redraw: () => void,
  ) {
    this.heardValue = value
  }

  /** What the control shows, while the appliance has `value`. */
  shown(value: T): T {
    return this.changed ? this.changed.value : value
  }

  /** The page heard the appliance's value: once nothing is on its way, the control follows it. */
  heard(value: T) {
    if (same(value, this.heardValue)) return
    this.heardValue = value
    if (!this.sending) this.follow()
  }

  /** One step, while the appliance has `value`: the value becomes what `update` makes of the value shown, and is saved. */
  change(value: T, update: (current: T) => T) {
    this.heard(value)
    const current = this.shown(value)
    const next = update(current)
    if (same(next, current)) return
    this.changed = { value: next }
    this.redraw()
    if (!this.sending) void this.send()
  }

  private async send() {
    this.sending = true
    let accepted = true
    for (let sent = this.changed; sent && accepted; ) {
      accepted = await this.save(sent.value).catch(() => false)
      // Steps taken meanwhile changed it again: that is the next write.
      sent = this.changed === sent ? undefined : this.changed
    }
    this.sending = false
    if (!accepted || (this.changed && same(this.changed.value, this.heardValue))) this.follow()
  }

  private follow() {
    if (!this.changed) return
    this.changed = undefined
    this.redraw()
  }
}

/**
 * The value a control shows, `value` as the appliance has it or as changed since, and how to change it
 * a step at a time: `change(current => next)`. `save` resolves `false` when the appliance refused.
 */
export function usePending<T>(value: T, save: (next: T) => Promise<boolean>): [T, (update: (current: T) => T) => void] {
  const [, redraw] = useReducer((n: number) => n + 1, 0)
  const latestSave = useRef(save)
  useEffect(() => {
    latestSave.current = save
  })
  const [pending] = useState(() => new PendingValue(value, (next) => latestSave.current(next), redraw))
  useEffect(() => pending.heard(value), [pending, value])
  return [pending.shown(value), (update) => pending.change(value, update)]
}
