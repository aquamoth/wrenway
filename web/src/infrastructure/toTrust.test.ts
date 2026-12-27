import { describe, expect, it } from 'vitest'
import type { Infrastructure } from '../api/client'
import { toTrust, toTrustTitle } from './toTrust'

const item = (id: string, kind: Infrastructure['spec']['kind'], needs_trust: boolean, waits_for?: string): Infrastructure => ({
  id,
  spec: { poe_off: [], kind, name: id, black_hole: false, trusted: !needs_trust },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust, online: true, ports: [], waits_for },
})

describe('what waits for trust', () => {
  it('has the one to trust first in front, and none that is trusted', () => {
    const all = [item('attic', 'access_point', true, 'hall'), item('office', 'switch', false), item('hall', 'switch', true)]
    expect(toTrust(all).map((i) => i.id)).toEqual(['hall', 'attic'])
  })

  it('is counted by kind', () => {
    const [hall, attic, porch] = [item('hall', 'switch', true), item('attic', 'access_point', true), item('porch', 'access_point', true)]
    expect(toTrustTitle([hall])).toBe('1 switch to trust')
    expect(toTrustTitle([hall, { ...hall, id: 'office' }])).toBe('2 switches to trust')
    expect(toTrustTitle([attic])).toBe('1 access point to trust')
    expect(toTrustTitle([hall, attic, porch])).toBe('1 switch and 2 access points to trust')
  })
})
