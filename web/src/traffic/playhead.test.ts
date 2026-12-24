import { describe, expect, it } from 'vitest'
import { Playhead, type Heard } from './playhead'

/** Runs a playhead at 60 frames a second against readings `every` seconds, and gives where it was at each frame. */
function run(playhead: Playhead, from: number, count: number, every: number, start = 1000, late = () => 0) {
  const frames: { t: number; now: number; end: number }[] = []
  let heard: Heard = { end: start, seconds: every, at: from * 1000 }
  for (let n = 0; n < count; n++) {
    const next = from + (n + 1) * every + late()
    for (let t = heard.at / 1000; t < next; t += 1 / 60) frames.push({ t, now: playhead.move(t * 1000, heard), end: heard.end })
    heard = { end: start + (n + 1) * every, seconds: every, at: next * 1000 }
  }
  return { frames, end: heard.end, clock: heard.at / 1000 }
}
/** How fast it ran from each frame to the next: 1 is as the clock. */
const speeds = (frames: { t: number; now: number }[]) => frames.slice(1).flatMap((f, n) => (f.t - frames[n].t > 0.001 ? (f.now - frames[n].now) / (f.t - frames[n].t) : []))

describe("the live chart's now", () => {
  it('runs evenly, and never past what is read', () => {
    let n = 0
    const { frames } = run(new Playhead(), 0, 30, 1, 1000, () => [0, 0.08, 0.02][n++ % 3])
    expect(frames.every((f) => f.now <= f.end)).toBe(true)
    const ran = speeds(frames.slice(60))
    expect(Math.min(...ran)).toBeGreaterThan(0.95)
    expect(Math.max(...ran)).toBeLessThan(1.05)
  })

  it('runs as evenly with a reading every 10 seconds, and glides nearer once they come every second', () => {
    const playhead = new Playhead()
    const slow = run(playhead, 0, 4, 10)
    for (const s of speeds(slow.frames)) expect(s).toBeCloseTo(1, 3)
    const fast = run(playhead, slow.clock, 40, 1, slow.end)
    const all = speeds([...slow.frames.slice(-1), ...fast.frames])
    // The first closer reading puts it right; from then on it only runs.
    expect(Math.min(...all)).toBeGreaterThanOrEqual(0)
    expect(Math.max(...all.slice(60))).toBeLessThan(1.5)
    const last = fast.frames[fast.frames.length - 1]
    expect(last.end - last.now).toBeLessThan(2.1)
  })

  it('waits where the readings end, and goes on from there', () => {
    const playhead = new Playhead()
    const heard = { end: 1000, seconds: 1, at: 0 }
    for (let t = 0; t < 20_000; t += 16) playhead.move(t, heard)
    expect(playhead.move(20_000, heard)).toBe(1000)
  })

  it('is right at once after the page was away, or the clock was set', () => {
    const playhead = new Playhead()
    playhead.move(0, { end: 1000, seconds: 1, at: 0 })
    expect(playhead.move(60_000, { end: 1060, seconds: 1, at: 60_000 })).toBe(1058)
    expect(playhead.move(60_016, { end: 500, seconds: 1, at: 60_016 })).toBe(498)
  })
})
