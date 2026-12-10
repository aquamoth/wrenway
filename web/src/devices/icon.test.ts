import { describe, expect, it } from 'vitest'
import type { Schemas } from '../api/client'
import { DEVICE_ICON, defaultDeviceIcon, OS_ICONS } from './icon'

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
    for (const [os, icon] of Object.entries(shown)) expect(defaultDeviceIcon(os as Schemas['LikelyOs'])).toBe(icon)
    expect(Object.keys(OS_ICONS).sort()).toEqual(Object.keys(shown).sort())
  })

  it('is the plain device’s while the system is unknown, or one this web UI doesn’t know', () => {
    expect(defaultDeviceIcon(null)).toBe(DEVICE_ICON)
    expect(defaultDeviceIcon(undefined)).toBe(DEVICE_ICON)
    expect(defaultDeviceIcon('plan9')).toBe(DEVICE_ICON)
  })
})
