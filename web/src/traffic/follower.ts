// Keeps a live chart's recording going (#386): it reads the history once, and puts every live reading
// after it. A reading that doesn't follow on the last, as after the page lost the router or its clock
// was set, has the history read again, as soon as it may be. Plain logic, no React; what it reads from is handed in.
import type { Heard } from './playhead'
import type { Reading, Recording } from './recording'

/** Not read again sooner than this after the last time, in milliseconds. */
const READ_AGAIN = 5_000
/** After this many live readings, a day of a second each, the history is read again, so they don't pile up for ever. */
const MANY = 86_400

/** Where the readings come from: the history, or what to say instead, and the live readings. */
export type Source = {
  history: () => Promise<{ recording: Recording; now: number } | { failed: string }>
  live: (heard: (reading: Reading) => void) => () => void
}

export class Follower {
  /** What is drawn; `undefined` until the history is read. */
  recording?: Recording
  heard?: Heard
  /** Why the history couldn't be read, in words, until it is. */
  failed?: string
  private reading = false
  private readAt = -Infinity
  private added = 0
  /** Whether a reading didn't follow on the last since the history was read. */
  private missed = false
  /** The live readings heard while the history is being read. */
  private meanwhile: Reading[] = []
  private stopped = true

  constructor(
    private readonly source: Source,
    private readonly clock = () => performance.now(),
  ) {}

  /** Follows until the call this gives. */
  start(): () => void {
    this.stopped = false
    const stop = this.source.live((reading) => this.hear(reading))
    void this.read()
    return () => {
      this.stopped = true
      stop()
    }
  }

  private hear(reading: Reading) {
    if (this.reading) this.meanwhile.push(reading)
    const { recording } = this
    if (!recording) return void this.read()
    const place = recording.place(reading)
    if (place === 'known') return
    if (place !== 'next') this.missed = true
    if ((this.missed || this.added >= MANY) && this.mayRead()) {
      // The history has this one too, unless it comes with what is heard meanwhile.
      this.meanwhile.push(reading)
      return void this.read()
    }
    if (place === 'before') return
    this.add(recording, reading)
    this.added++
  }

  private add(recording: Recording, reading: Reading) {
    recording.add(reading)
    this.heard = { end: reading.at, seconds: reading.seconds, at: this.clock() }
  }

  private mayRead = () => !this.reading && this.clock() - this.readAt >= READ_AGAIN

  private async read() {
    if (!this.mayRead()) return
    this.reading = true
    const answer = await this.source.history()
    this.reading = false
    this.readAt = this.clock()
    const meanwhile = this.meanwhile.splice(0)
    if (this.stopped) return
    if ('failed' in answer) {
      this.failed = answer.failed
      return
    }
    const { recording, now } = answer
    this.failed = undefined
    this.added = 0
    this.missed = false
    this.recording = recording
    const end = recording.end ?? now
    this.heard = { end, seconds: recording.end === undefined ? 10 : Math.min(recording.length(end), 10), at: this.clock() - Math.max(now - end, 0) * 1000 }
    for (const reading of meanwhile) {
      const place = recording.place(reading)
      if (place === 'later') this.missed = true
      if (place === 'next' || place === 'later') this.add(recording, reading)
    }
  }
}
