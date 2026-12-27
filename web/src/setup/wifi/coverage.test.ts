import { describe, expect, it } from 'vitest'
import type { Infrastructure, Schemas } from '../../api/client'
import { wifiInstructions } from './coverage'

const ap = (id: string, state?: Schemas['AdoptionState']): Infrastructure => ({
  id,
  spec: { poe_off: [], name: id, kind: 'access_point', trusted: true, black_hole: false },
  status: { shown: true, dhcp_server: false, online: true, over_wifi: false, needs_trust: false, adoptable: false, ports: [], adoption: state && { state } },
})

describe('Wi-Fi setup instructions', () => {
  it('applies the shared settings to both adopted APs at activation, before any radio status exists', () => {
    const aps = [ap('Upstairs', 'adopted'), ap('Downstairs', 'adopted')]
    expect(wifiInstructions(aps)).toEqual(['When you select Activate, Wrenway will set this Wi-Fi name and password on Upstairs and Downstairs.'])
  })

  it('keeps the built-in radio and offline adopted AP out of the manual instructions', () => {
    const router = ap('Router')
    router.spec.kind = 'appliance'
    const offline = ap('Landing', 'adopted')
    offline.status.online = false
    expect(wifiInstructions([router, offline, ap('Study')])).toEqual([
      'When you select Activate, Wrenway will set this Wi-Fi name and password on Router and Landing.',
      'Set the same Wi-Fi name and password on Study by hand.',
    ])
  })

  it('distinguishes adoption in progress from APs still awaiting adoption', () => {
    expect(wifiInstructions([ap('Hall', 'adopting'), ap('Loft', 'offered')])).toEqual([
      'Wrenway is adopting Hall. Wi-Fi starts once adoption and activation are complete.',
      'Set the same Wi-Fi name and password on Loft by hand.',
    ])
  })
})
