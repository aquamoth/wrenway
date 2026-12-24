import { describe, expect, it, vi } from 'vitest'
import { Follower } from './follower'
import { ONLY, Recording, type Reading } from './recording'

const reading = (at: number, seconds = 1, received = 100): Reading => ({ at, seconds, bytes: [{ lane: ONLY, received, sent: 0 }] })
/** A history that ends at `end`, ten seconds of it. */
const until = (end: number) => ({ recording: new Recording({ starts: [end - 10], seconds: [10], series: [{ group: null, received_bytes: [0], sent_bytes: [0], peak_received_bps: [0], peak_sent_bps: [0] }] }, false), now: end })

/** A follower whose history the test answers, and whose readings it sends. */
function following() {
  let clock = 0
  const answers: ((answer: ReturnType<typeof until> | { failed: string }) => void)[] = []
  const history = vi.fn(() => new Promise<ReturnType<typeof until> | { failed: string }>((answer) => answers.push(answer)))
  let hear = (_: Reading) => {}
  const follower = new Follower({ history, live: (heard) => ((hear = heard), () => {}) }, () => clock)
  follower.start()
  return {
    follower,
    history,
    hear: (r: Reading) => hear(r),
    pass: (ms: number) => (clock += ms),
    answer: async (a: ReturnType<typeof until> | { failed: string }) => {
      answers.shift()!(a)
      await new Promise((r) => setTimeout(r, 0))
    },
  }
}

describe('following the traffic', () => {
  it('reads the history once, and puts the readings after it, those heard meanwhile too', async () => {
    const { follower, history, hear, answer } = following()
    hear(reading(1000, 10))
    hear(reading(1001))
    await answer(until(1000))
    expect(follower.recording!.end).toBe(1001)
    hear(reading(1002))
    hear(reading(1003))
    expect(follower.recording!.end).toBe(1003)
    expect(follower.heard).toMatchObject({ end: 1003, seconds: 1 })
    expect(history).toHaveBeenCalledTimes(1)
  })

  it('reads it again when a reading doesn’t follow on the last, as after the router was lost', async () => {
    const { follower, history, hear, pass, answer } = following()
    await answer(until(1000))
    pass(60_000)
    hear(reading(1060))
    expect(history).toHaveBeenCalledTimes(2)
    // What it had stays until the new is here.
    expect(follower.recording!.end).toBe(1000)
    hear(reading(1061))
    await answer(until(1060))
    expect(follower.recording!.end).toBe(1061)
  })

  it('reads it again when the router’s clock was set back', async () => {
    const { follower, history, hear, pass, answer } = following()
    await answer(until(5000))
    pass(10_000)
    hear(reading(1000))
    expect(history).toHaveBeenCalledTimes(2)
    await answer(until(1000))
    expect(follower.recording!.end).toBe(1000)
  })

  it('goes on after a gap rather than read it over and over', async () => {
    const { follower, history, hear, pass, answer } = following()
    await answer(until(1000))
    for (let n = 1; n <= 4; n++) {
      pass(1000)
      hear(reading(1000 + n * 3))
    }
    expect(history).toHaveBeenCalledTimes(1)
    expect(follower.recording!.end).toBe(1012)
  })

  it('reads it again as soon as it may, though the readings follow on by then', async () => {
    const { follower, history, hear, pass, answer } = following()
    await answer(until(1000))
    // 1001 and 1002 are lost, too soon after the history was read.
    for (let n = 3; n <= 7; n++) {
      pass(1000)
      hear(reading(1000 + n))
    }
    expect(history).toHaveBeenCalledTimes(2)
    hear(reading(1008))
    await answer(until(1007))
    expect(follower.recording!.end).toBe(1008)
    expect(follower.recording!.length(1002)).toBe(10)
    // Once is enough.
    pass(60_000)
    hear(reading(1009))
    expect(history).toHaveBeenCalledTimes(2)
  })

  it('reads it again when one was lost while it was being read', async () => {
    const { history, hear, pass, answer } = following()
    hear(reading(1003))
    await answer(until(1000))
    pass(5000)
    hear(reading(1004))
    expect(history).toHaveBeenCalledTimes(2)
  })

  it('goes on for hours without reading it again, and once a day does, so the readings don’t pile up', async () => {
    const { history, hear, pass, answer } = following()
    await answer(until(1000))
    for (let n = 1; n <= 86_400; n++) {
      pass(1000)
      hear(reading(1000 + n))
    }
    expect(history).toHaveBeenCalledTimes(1)
    hear(reading(1000 + 86_401))
    expect(history).toHaveBeenCalledTimes(2)
  })

  it('says why it can’t be read, and tries again with a later reading', async () => {
    const { follower, history, hear, pass, answer } = following()
    await answer({ failed: "Couldn't reach the router. Try again." })
    expect(follower.failed).toBe("Couldn't reach the router. Try again.")
    hear(reading(1001))
    expect(history).toHaveBeenCalledTimes(1)
    pass(10_000)
    hear(reading(1011, 10))
    expect(history).toHaveBeenCalledTimes(2)
    await answer(until(1011))
    expect(follower.failed).toBeUndefined()
    expect(follower.recording!.end).toBe(1011)
  })
})
