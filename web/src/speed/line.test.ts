import { describe, expect, it } from 'vitest'
import { delayText, figures, shortLine, stateLine, type SpeedTest } from './line'

const status = (over: Partial<SpeedTest['status']>): SpeedTest['status'] => ({ server: null, port_mbps: 1000, cannot: null, run: null, last: null, failure: null, ...over })
const last = { measured_at: '2030-01-01T12:00:00Z', download_bps: 940_000_000, upload_bps: 402_000_000, delay_us: 9_400, port_mbps: 1000, slow: false }
const when = () => 'then'

describe('a speed test', () => {
  it('shows what it has measured so far while it runs, not the last result', () => {
    const run = { phase: 'upload', bps: 80_000_000, delay_us: 9_400, download_bps: 250_000_000 } as const
    expect(figures(status({ run, last }))).toEqual({ down: 250_000_000, up: 80_000_000, delay: 9_400 })
    expect(stateLine(status({ run, last }), when)).toEqual({ tone: 'busy', text: 'Measuring the upload…' })
    expect(shortLine(status({ run }), 'Mbit/s').text).toBe('Upload · 80 Mbit/s')
  })

  it('says when it was measured, and calls out one slow for its port', () => {
    expect(stateLine(status({ last }), when)).toEqual({ tone: 'plain', text: 'then' })
    expect(stateLine(status({ last: { ...last, slow: true } }), when)).toEqual({ tone: 'attention', text: 'Slow for its port · then' })
    expect(shortLine(status({ last }), 'Mbit/s')).toEqual({ tone: 'plain', text: '940 down · 402 up Mbit/s' })
    expect(shortLine(status({ last }), 'MB/s').text).toBe('118 down · 50 up MB/s')
  })

  it('keeps the last result in sight while it is offline, but not once it failed', () => {
    expect(stateLine(status({ last, cannot: 'offline' }), when).text).toBe('then')
    expect(stateLine(status({ cannot: 'offline' }), when).text).toBe('Offline.')
    expect(shortLine(status({ last, failure: "It didn't answer." }), 'Mbit/s')).toEqual({ tone: 'attention', text: "It didn't answer." })
  })

  it('says a model can’t be measured', () => {
    expect(shortLine(status({ cannot: 'model' }), 'Mbit/s').text).toBe("This model can't be measured.")
  })

  it('gives a delay in milliseconds', () => {
    expect([20, 400, 9_400].map(delayText)).toEqual(['0.1 ms', '0.4 ms', '9 ms'])
  })
})
