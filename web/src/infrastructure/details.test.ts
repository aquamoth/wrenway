import { describe, expect, it } from 'vitest'
import type { Infrastructure, Schemas } from '../api/client'
import { firmwareRows, guardRow, installable, wifiRows } from './details'

type Radio = Schemas['RadioStatus']
const adoption = (radio?: Radio): Schemas['Adoption'] => ({ state: 'adopted', retry: false, recovery_password_available: false, asks_label_password: false, radio })
const ap = (radio?: Radio, online = true): Infrastructure => ({
  id: '3',
  spec: { poe_off: [], kind: 'access_point', name: 'Attic AP', black_hole: false, trusted: true },
  status: { shown: true, dhcp_server: false, adoptable: false, over_wifi: false, needs_trust: false, online, ports: [], adoption: adoption(radio) },
})
const radio = (more: Partial<Radio> = {}): Radio => ({ current: true, updating: false, restored: false, ...more })
const texts = (item: Infrastructure) => wifiRows(item).map(({ label, value }) => `${label}: ${value.text}`)

describe('guardRow', () => {
  it('says whether other DHCP servers are kept from its clients', () => {
    expect(guardRow({ ...adoption(), guarded_uplink: 8 }).value.text).toBe('Blocked')
    expect(guardRow({ ...adoption(), guard_unavailable: true }).value.text).toBe('Not blocked')
    expect(guardRow(adoption()).value.text).toBe('Unknown')
  })
})

describe('wifiRows', () => {
  it('says how the household’s Wi-Fi is on an adopted access point, with nothing while it is offline', () => {
    expect(texts(ap())).toEqual(['Wi-Fi: Starts at Activate'])
    expect(texts(ap(radio()))).toEqual(['Wi-Fi: On'])
    expect(texts(ap(radio({ restored: true })))).toEqual(['Wi-Fi: On, a local change undone'])
    expect(texts(ap(radio({ current: false, updating: true })))).toEqual(['Wi-Fi: Updating…'])
    expect(texts(ap(radio({ current: false, failure: 'It took too long.' })))).toEqual(['Wi-Fi: Not updated'])
    expect(texts(ap(radio(), false))).toEqual([])
  })

  it('says what it does with groups and roaming, orange only where it could do better', () => {
    expect(texts(ap(radio({ group_vlans: true, fast_handover: true })))).toEqual(['Wi-Fi: On', 'Groups on Wi-Fi: Kept apart'])
    const unsupported = { group_vlans: 'unsupported', fast_handover: 'unsupported', restores_hand_edits: false, reads_clients: false, measures_coverage: false } as const
    const plain = ap(radio({ group_vlans: false, fast_handover: false, capabilities: unsupported }))
    expect(texts(plain)).toEqual(['Wi-Fi: On', 'Groups on Wi-Fi: Not kept apart by this model', 'Fast roaming: Not on this model'])
    expect(wifiRows(plain)[1].value.tone).toBe('plain')
    expect(wifiRows(ap(radio({ group_vlans: false })))[1].value.tone).toBe('bad')
  })
})

describe('firmwareRows', () => {
  const on = (upgrade?: Schemas['DeviceUpgrade'], online = true): Infrastructure => {
    const item = ap(undefined, online)
    return { ...item, status: { ...item.status, adoption: { ...adoption(), firmware: 'V7.12(ACGE.0)', upgrade } } }
  }
  const rows = (item: Infrastructure) => firmwareRows(item).map(({ label, value }) => `${label}: ${value.text}`)
  const newer = { version: 'V7.12(ACGE.1)', installs: true }

  it('tells the version it runs, and a newer one when there is one', () => {
    expect(rows(on())).toEqual(['Firmware: V7.12(ACGE.0)'])
    expect(rows(on({ newer }))).toEqual(['Firmware: V7.12(ACGE.0)', 'Newer firmware: V7.12(ACGE.1)'])
    expect(rows(on({ newer: null, unreachable: true }))).toEqual(['Firmware: V7.12(ACGE.0)', "Newer firmware: Couldn't be looked up"])
    expect(rows(ap())).toEqual([])
  })

  it('offers the upgrade where the router can install it, while it is online and not upgraded already', () => {
    expect(installable(on({ newer }))).toBe('V7.12(ACGE.1)')
    expect(installable(on({ newer }, false))).toBeUndefined()
    expect(installable(on({ newer, upgrading: true }))).toBeUndefined()
    expect(installable(on({ newer: { ...newer, installs: false } }))).toBeUndefined()
  })
})
