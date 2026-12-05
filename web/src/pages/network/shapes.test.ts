import { describe, expect, it } from 'vitest'
import type { Attach, Node } from './scheme'
import { ATTENTION, BLUE, cableColour, cableWidth } from './shapes'

const node: Node = { key: 'device:1', id: '1', kind: 'device', name: 'phone', online: true, ports: [], children: [] }

describe('a cable', () => {
  it('runs solid blue from an access point to a Wi-Fi device, as the Internet’s does, and grey on a wire', () => {
    const wifi: Attach = { wifi: true, signal: -48, item: node }
    expect(cableColour(wifi)).toBe(BLUE)
    expect(cableColour(undefined, true)).toBe(BLUE)
    expect(cableColour({ wifi: false, port: 2, item: node })).toBe('#94a3b8')
    expect(cableWidth(undefined, true)).toBe(2)
  })

  it('is orange where an open anomaly is, Wi-Fi or not', () => {
    expect(cableColour({ wifi: true, attention: true, item: node })).toBe(ATTENTION)
    expect(cableColour({ wifi: false, port: 2, attention: true, item: node })).toBe(ATTENTION)
  })
})
