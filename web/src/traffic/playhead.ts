// Where a live chart's right edge is (#386): it runs smoothly on this browser's clock, a little more
// than one reading behind the latest, so the slice of time at the edge is always whole. Plain logic.

/** The latest reading a page has: when it ended by the appliance's clock, how many seconds long it was, and when the page heard it, on the page's own clock in milliseconds. */
export type Heard = { end: number; seconds: number; at: number }

/** Beyond this many seconds from where it should be, it goes there at once. */
const FAR = 30

export class Playhead {
  private now?: number
  private drawn = 0
  /** Whether readings come closely: until then it jumps ahead to where it should be, and from then on glides. */
  private close = false

  /** Where the right edge is at `clock`, on the page's clock in milliseconds. */
  move(clock: number, heard: Heard): number {
    const elapsed = (clock - heard.at) / 1000
    const due = Math.min(heard.end, heard.end + elapsed - heard.seconds - 1)
    const passed = (clock - this.drawn) / 1000
    this.drawn = clock
    // The page was away, the appliance's clock was set, or it only just began.
    if (this.now === undefined || passed > 2 || Math.abs(due - this.now) > FAR || (!this.close && due > this.now)) this.now = due
    // A little faster or slower until it is where it should be, never backwards.
    else this.now = Math.min(this.now + passed * Math.min(Math.max(1 + (due - this.now) * 0.3, 0), 4), Math.max(heard.end, this.now))
    if (heard.seconds < 5) this.close = true
    return this.now
  }
}
