import { describe, expect, it, vi } from 'vitest'
import { PendingValue } from './pending'

const WEEKDAYS = ['mon', 'tue', 'wed', 'thu', 'fri']
const toggled = (items: string[], item: string) => (items.includes(item) ? items.filter((i) => i !== item) : [...items, item])

/** A save the test answers by hand, one write at a time, as a slow appliance does. */
function slowSave() {
  const writes: { value: string[]; answer: (accepted: boolean) => Promise<void> }[] = []
  const save = vi.fn(
    (value: string[]) =>
      new Promise<boolean>((resolve) =>
        writes.push({
          value,
          answer: async (accepted) => {
            resolve(accepted)
            // Let the writer go on.
            await new Promise((r) => setTimeout(r, 0))
          },
        }),
      ),
  )
  return { save, writes }
}

describe('a value changed faster than the appliance answers', () => {
  it('builds each step on the one before, and saves what the steps made once the first write is answered', async () => {
    const { save, writes } = slowSave()
    const pending = new PendingValue(WEEKDAYS, save, () => {})

    pending.change(WEEKDAYS, (days) => toggled(days, 'sat'))
    // The appliance hasn't answered: the page still hears Monday to Friday.
    pending.change(WEEKDAYS, (days) => toggled(days, 'sun'))

    expect(pending.shown(WEEKDAYS)).toEqual([...WEEKDAYS, 'sat', 'sun'])
    expect(writes.map((w) => w.value)).toEqual([[...WEEKDAYS, 'sat']])
    await writes[0].answer(true)
    expect(writes.map((w) => w.value)).toEqual([[...WEEKDAYS, 'sat'], [...WEEKDAYS, 'sat', 'sun']])
    await writes[1].answer(true)
    expect(save).toHaveBeenCalledTimes(2)
  })

  it('shows what was saved until the appliance says so, then follows the appliance', async () => {
    const { save, writes } = slowSave()
    const pending = new PendingValue(WEEKDAYS, save, () => {})
    pending.change(WEEKDAYS, (days) => toggled(days, 'sat'))
    await writes[0].answer(true)
    // Answered, but the live topic hasn't said yet.
    expect(pending.shown(WEEKDAYS)).toEqual([...WEEKDAYS, 'sat'])
    const saved = ['sat', ...WEEKDAYS]
    pending.heard(saved)
    expect(pending.shown(saved)).toEqual(saved)
  })

  it('follows the appliance at once when it refused, dropping the steps built on what it refused', async () => {
    const { save, writes } = slowSave()
    const redraw = vi.fn()
    const pending = new PendingValue(WEEKDAYS, save, redraw)
    pending.change(WEEKDAYS, (days) => toggled(days, 'sat'))
    pending.change(WEEKDAYS, (days) => toggled(days, 'sun'))
    await writes[0].answer(false)
    expect(pending.shown(WEEKDAYS)).toEqual(WEEKDAYS)
    expect(writes).toHaveLength(1)
    expect(redraw).toHaveBeenCalledTimes(3)
  })

  it('makes no write for a step that changes nothing', () => {
    const { save } = slowSave()
    const pending = new PendingValue(WEEKDAYS, save, () => {})
    pending.change(WEEKDAYS, (days) => days.filter(() => true))
    expect(save).not.toHaveBeenCalled()
  })

  it('builds on the appliance value it hears while nothing is on its way', async () => {
    const { save, writes } = slowSave()
    const pending = new PendingValue(WEEKDAYS, save, () => {})
    pending.change(['mon'], (days) => toggled(days, 'tue'))
    expect(writes[0].value).toEqual(['mon', 'tue'])
  })
})
