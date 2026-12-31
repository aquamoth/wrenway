import { describe, expect, it } from 'vitest'
import type { Schemas } from '../api/client'
import { DEVICE_ICON, defaultDeviceIcon, KIND_ICONS, OS_ICONS } from './icon'

describe('a device’s default icon', () => {
  it('is its likely system’s (#224): a logo where the system has one, Linux’s neutral terminal, a distribution’s only where recognised', () => {
    const shown: Record<Schemas['LikelyOs'], string> = {
      windows: 'tabler:brand-windows',
      macos: 'tabler:brand-apple',
      ios: 'tabler:brand-apple',
      android: 'tabler:brand-android',
      linux: 'tabler:terminal-2',
      ubuntu: 'tabler:brand-ubuntu',
      debian: 'tabler:brand-debian',
    }
    for (const [os, icon] of Object.entries(shown)) expect(defaultDeviceIcon({ likely_os: os })).toBe(icon)
    expect(Object.keys(OS_ICONS).sort()).toEqual(Object.keys(shown).sort())
  })

  it('is the plain device’s while the system is unknown, or one this web UI doesn’t know', () => {
    expect(defaultDeviceIcon(null)).toBe(DEVICE_ICON)
    expect(defaultDeviceIcon(undefined)).toBe(DEVICE_ICON)
    expect(defaultDeviceIcon({ likely_os: null, likely_kind: null })).toBe(DEVICE_ICON)
    expect(defaultDeviceIcon({ likely_os: 'plan9' })).toBe(DEVICE_ICON)
  })

  it('is what it likely is before its system’s (#506), and its system’s while that is one this web UI doesn’t know', () => {
    const shown: Record<Schemas['LikelyKind'], string> = { tv: 'tabler:device-tv', speaker: 'tabler:device-speaker', printer: 'tabler:printer' }
    for (const [kind, icon] of Object.entries(shown)) expect(defaultDeviceIcon({ likely_kind: kind, likely_os: 'android' })).toBe(icon)
    expect(KIND_ICONS).toEqual(shown)
    expect(defaultDeviceIcon({ likely_kind: 'boat', likely_os: 'android' })).toBe('tabler:brand-android')
  })
})
