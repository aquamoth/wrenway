import { describe, expect, it } from 'vitest'
import { qrCode, wifiText } from './wifiCode'

describe('the Wi-Fi as text a camera joins', () => {
  it('is in the WIFI: format, for WPA', () => {
    expect(wifiText('Home', 'correct horse')).toBe('WIFI:T:WPA;S:Home;P:correct horse;;')
  })

  it('escapes what the format gives a meaning', () => {
    expect(wifiText('a;b,c', 'p:q"r\\s')).toBe('WIFI:T:WPA;S:a\\;b\\,c;P:p\\:q\\"r\\\\s;;')
  })
})

describe('the QR code', () => {
  it('is square, with one unit square per dark module', () => {
    const { size, path } = qrCode(wifiText('Home', 'correct horse'))
    // Version 2 or more: 25 modules and up, 4 more each version.
    expect(size).toBeGreaterThanOrEqual(25)
    expect((size - 17) % 4).toBe(0)
    expect(path).toMatch(/^(M\d+ \d+h1v1h-1z)+$/)
    // The finder pattern's corner, top left, is dark.
    expect(path.startsWith('M0 0h1v1h-1z')).toBe(true)
  })

  it('grows with the text, and takes letters beyond ASCII', () => {
    const short = qrCode(wifiText('Home', 'correct horse'))
    const long = qrCode(wifiText('Café on the second floor', 'a much longer password than before, by far'))
    expect(long.size).toBeGreaterThan(short.size)
  })
})
