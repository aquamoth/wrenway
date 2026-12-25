// How a speed test reads (#417): plain logic, no drawing. A new phase or reason in the API fails the
// build here until it has words.
import type { Schemas } from '../api/client'
import { speedIn, type TrafficUnit } from '../ui/trafficUnit'

export type SpeedTest = Schemas['SpeedTest']
type Status = SpeedTest['status']

/** The id of the internet's speed test; a node's has the node's. */
export const INTERNET = 'internet'

export type SpeedLine = { tone: 'plain' | 'busy' | 'attention'; text: string }

const PHASE: Record<Schemas['SpeedTestPhase'], string> = {
  waiting: 'Waiting…',
  starting: 'Starting…',
  delay: 'Measuring the delay…',
  download: 'Measuring the download…',
  upload: 'Measuring the upload…',
}

const CANNOT: Record<Schemas['SpeedTestCannot'], string> = {
  model: "This model can't be measured.",
  not_adopted: 'Adopt it to measure it.',
  offline: 'Offline.',
  no_internet: 'No internet.',
}

/** The three figures, as far as they are measured: the test under way's while one is, or the last one's. */
export function figures({ run, last }: Status): { down?: number; up?: number; delay?: number } {
  if (run) {
    const now = run.bps ?? undefined
    return {
      down: run.phase === 'download' ? now : (run.download_bps ?? undefined),
      up: run.phase === 'upload' ? now : undefined,
      delay: run.delay_us ?? undefined,
    }
  }
  return last ? { down: last.download_bps, up: last.upload_bps, delay: last.delay_us ?? undefined } : {}
}

/** A delay: "0.4 ms", "9 ms". */
export function delayText(us: number): string {
  const ms = us / 1000
  return `${ms < 1 ? Math.max(0.1, Math.round(ms * 10) / 10) : Math.round(ms)} ms`
}

/** The one line under the figures: how the test goes, why it failed or can't run, or when it was measured. */
export function stateLine({ run, failure, cannot, last }: Status, when: (at: string) => string): SpeedLine {
  if (run) return { tone: 'busy', text: PHASE[run.phase] }
  if (failure) return { tone: 'attention', text: failure }
  if (cannot === 'model') return { tone: 'plain', text: CANNOT[cannot] }
  if (last) return last.slow ? { tone: 'attention', text: `Slow for its port · ${when(last.measured_at)}` } : { tone: 'plain', text: when(last.measured_at) }
  return { tone: 'plain', text: cannot ? CANNOT[cannot] : 'Not measured yet.' }
}

/** A test in one line, where a list or a card has no room for more: what it measured first. */
export function shortLine(status: Status, unit: TrafficUnit): SpeedLine {
  const { run, failure, cannot, last } = status
  const now = run?.bps
  if (run && now != null) return { tone: 'busy', text: `${run.phase === 'upload' ? 'Upload' : 'Download'} · ${speedIn(now, unit)} ${unit}` }
  if (run || failure || cannot === 'model' || !last) return stateLine(status, () => '')
  return { tone: last.slow ? 'attention' : 'plain', text: `${speedIn(last.download_bps, unit)} down · ${speedIn(last.upload_bps, unit)} up ${unit}` }
}
